mod extra;
use anyhow::{Context, Result, ensure};
pub use extra::file;
use ort::{session::Session, value::Tensor};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    path::Path,
};

struct Dictionary {
    ids: HashMap<String, i64>,
    lex: HashMap<String, String>,
}
impl Dictionary {
    fn load(root: &Path, melo: bool) -> Result<Self> {
        let tokens = fs::read_to_string(root.join("tokens.txt"))?;
        let ids: HashMap<_, _> = tokens
            .lines()
            .filter_map(|l| {
                let (a, b) = l.split_once(' ')?;
                Some((a.to_owned(), b.trim().parse::<i64>().ok()?))
            })
            .collect();
        let dictionary = fs::read_to_string(root.join("lexicon.txt"))?;
        let mut lex = HashMap::new();
        for line in dictionary.lines() {
            if let Some((word, phones)) = line.split_once(' ') {
                lex.insert(word.to_owned(), phones.to_owned());
            }
        }
        ensure!(
            melo || ["sil", "sp", "eos"].iter().all(|k| ids.contains_key(*k)),
            "音素表缺少必需标记"
        );
        Ok(Self { ids, lex })
    }
    fn phonemes(&self, text: &str) -> Result<Vec<i64>> {
        let Self { ids, lex } = self;
        let mut out = vec![ids["sil"]];
        let mut s = text;
        while let Some(ch) = s.chars().next() {
            if ch.is_whitespace() || "，。？！；：、…,.:;!?—“”‘’（）()《》#".contains(ch)
            {
                if out.last() != ids.get("sp") {
                    out.push(ids["sp"]);
                }
                s = &s[ch.len_utf8()..];
                continue;
            }
            let mut ends = s
                .char_indices()
                .take(8)
                .map(|(i, c)| i + c.len_utf8())
                .collect::<Vec<_>>();
            let (len, phones) = ends
                .drain(..)
                .rev()
                .find_map(|i| lex.get(&s[..i]).map(|p| (i, p.as_str())))
                .with_context(|| format!("字典不支持「{ch}」，请改写为中文"))?;
            for phone in phones.split_whitespace() {
                out.push(*ids.get(phone).context("未知音素")?);
            }
            s = &s[len..];
        }
        ensure!(out.len() > 2, "请输入中文台词");
        out.push(ids["eos"]);
        Ok(out)
    }
}
// The RPC loop is single threaded. Move the session out during a request:
// errors discard it, and switching models releases the previous weights first.
struct Resident {
    key: String,
    session: Session,
    dictionary: Option<Dictionary>,
}
thread_local! {static SLOT:std::cell::RefCell<Option<Resident>>=const{std::cell::RefCell::new(None)};}
pub fn unload() {
    SLOT.with(|slot| slot.take());
}
fn acquire(req: &Value, build: impl FnOnce() -> Result<Session>) -> Result<(Resident, bool)> {
    let key = if !crate::DML
        && req["op"] == "run"
        && req["retain"] == true
        && req["digest"].is_string()
    {
        serde_json::json!([req["path"], req["adapter"], req["digest"]]).to_string()
    } else {
        String::new()
    };
    if let Some(old) = SLOT.with(|slot| slot.take())
        && !key.is_empty()
        && old.key == key
    {
        return Ok((old, true));
    }
    Ok((
        Resident {
            key,
            session: build()?,
            dictionary: None,
        },
        false,
    ))
}
fn wav(audio: &[f32], rate: u32) -> Result<Vec<u8>> {
    ensure!(
        !audio.is_empty()
            && audio.iter().all(|x| x.is_finite())
            && audio.iter().any(|x| x.abs() > 0.0001),
        "无有效音频"
    );
    let n = u32::try_from(audio.len() * 2)?;
    let mut v = Vec::with_capacity(n as usize + 44);
    v.extend(b"RIFF");
    v.extend((36 + n).to_le_bytes());
    v.extend(b"WAVEfmt ");
    for x in [16u32, 65537, rate, rate * 2, 1048578] {
        v.extend(x.to_le_bytes());
    }
    v.extend(b"data");
    v.extend(n.to_le_bytes());
    for x in audio {
        v.extend(((x.clamp(-1., 1.) * 32767.) as i16).to_le_bytes());
    }
    Ok(v)
}
pub fn run(req: &Value) -> Result<Value> {
    let root = Path::new(req["path"].as_str().context("缺少路径")?);
    ensure!(
        !cfg!(feature = "directml") || req["adapter"] == "modnet",
        "DirectML 仅支持 MODNet"
    );
    if req["adapter"] == "modnet" {
        return matte(root, req);
    }
    let melo = req["adapter"] == "melo";
    if !melo && req["adapter"] != "vits-zh" {
        return extra::run(root, req);
    }
    let start = std::time::Instant::now();
    let (mut resident, reused) = acquire(req, || {
        Ok(builder(false)?.commit_from_file(root.join(if melo {
            "model.int8.onnx"
        } else {
            "vits-aishell3.int8.onnx"
        }))?)
    })?;
    if resident.dictionary.is_none() {
        resident.dictionary = Some(Dictionary::load(root, melo)?);
    }
    let dictionary = resident.dictionary.as_ref().unwrap();
    let session = &mut resident.session;
    let mut inference_us = 0u128;
    let load = start.elapsed();
    let mut first = None;
    let mut steady = None;
    crate::progress(req, "infer");
    let mut stdout: Box<dyn Write> = if req.get("op").is_some() {
        Box::new(fs::File::create(
            req["output"].as_str().context("缺少输出")?,
        )?)
    } else {
        Box::new(io::stdout())
    };
    for line in req["lines"].as_array().context("缺少台词")? {
        let text = line["text"].as_str().context("台词格式错误")?;
        ensure!(text.chars().count() <= 300, "每条台词最多 300 字，请拆分");
        let sid = line["voiceType"].as_u64().context("无效音色")?;
        ensure!(sid < 174, "本地音色 ID 应为 0–173");
        let speed = line["speed"].as_f64().unwrap_or(1.).clamp(0.25, 3.) as f32;
        let (x, tones) = if melo {
            extra::phones(dictionary, text)?
        } else {
            (dictionary.phonemes(text)?, vec![])
        };
        let len = x.len();
        let inputs = if melo {
            ort::inputs![
                Tensor::from_array(([1, len], x))?,
                Tensor::from_array(([1], vec![len as i64]))?,
                Tensor::from_array(([1, len], tones))?,
                Tensor::from_array(([1], vec![1i64]))?,
                Tensor::from_array(([1], vec![0.667f32]))?,
                Tensor::from_array(([1], vec![1f32 / speed]))?,
                Tensor::from_array(([1], vec![0.8f32]))?
            ]
            .into_iter()
            .collect::<Vec<_>>()
        } else {
            ort::inputs![
                Tensor::from_array(([1, len], x))?,
                Tensor::from_array(([1], vec![len as i64]))?,
                Tensor::from_array(([1], vec![0.667f32]))?,
                Tensor::from_array(([1], vec![1f32 / speed]))?,
                Tensor::from_array(([1], vec![0.8f32]))?,
                Tensor::from_array(([1], vec![sid as i64]))?
            ]
            .into_iter()
            .collect::<Vec<_>>()
        };
        let start = std::time::Instant::now();
        let mut output = session.run(inputs.as_slice())?;
        inference_us += start.elapsed().as_micros();
        if first.is_none() {
            first = Some(start.elapsed().as_micros());
            if req["op"] == "benchmark" {
                drop(output);
                crate::progress(req, "steady");
                let start = std::time::Instant::now();
                output = session.run(inputs.as_slice())?;
                steady = Some(start.elapsed().as_micros());
            }
        }
        let bytes = wav(
            output[0].try_extract_tensor::<f32>()?.1,
            if melo { 44100 } else { 8000 },
        )?;
        stdout.write_all(&(bytes.len() as u32).to_le_bytes())?;
        stdout.write_all(&bytes)?;
        stdout.flush()?;
    }
    ensure!(req["op"] != "benchmark" || first.is_some(), "缺少基准输入");
    Ok(finish(
        req,
        resident,
        serde_json::json!({"reused":reused,"inferenceUs":inference_us,"execution":"cpu","loadUs":load.as_micros(),"firstUs":first,"steadyUs":steady}),
    ))
}
fn matte(root: &Path, req: &Value) -> Result<Value> {
    use image::{
        GrayImage,
        imageops::{FilterType::Triangle, resize},
    };
    crate::progress(req, "prepare");
    let mut reader = image::ImageReader::open(req["image"].as_str().context("缺少图片")?)?
        .with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12000);
    limits.max_image_height = Some(12000);
    limits.max_alloc = Some(160_000_000);
    reader.limits(limits);
    let mut src = reader.decode()?.into_rgba8();
    let (w, h) = src.dimensions();
    ensure!(
        w > 0 && h > 0 && w as u64 * h as u64 <= 32_000_000,
        "图片过大或为空"
    );
    let scale = (512. / w.min(h) as f32).min(1024. / w.max(h) as f32);
    let side = |x: u32| ((x as f32 * scale / 32.).round() as u32).max(1) * 32;
    let (x, y) = (side(w), side(h));
    let small = resize(&src, x, y, Triangle);
    let mut data = Vec::new();
    for i in 0..3 {
        data.extend(small.pixels().map(|p| p[i] as f32 / 127.5 - 1.));
    }
    let mixed = req["allowPartial"] == true;
    let profile = req["profileDir"]
        .as_str()
        .filter(|_| cfg!(feature = "directml"));
    crate::progress(req, "compile");
    let start = std::time::Instant::now();
    let (mut resident, reused) = acquire(req, || {
        let mut options = builder(mixed)?;
        if let Some(dir) = profile {
            options = options
                .with_profiling(Path::new(dir).join("ort"))
                .map_err(|e| anyhow::anyhow!("{e}"))?;
        }
        Ok(options.commit_from_file(root.join("model.onnx"))?)
    })?;
    let session = &mut resident.session;
    let load = start.elapsed();
    let input = Tensor::from_array(([1, 3, y as usize, x as usize], data))?;
    crate::progress(req, "infer");
    let start = std::time::Instant::now();
    let mut out = session.run(ort::inputs![&input])?;
    let first = start.elapsed();
    let mut steady = None;
    if req["op"] == "benchmark" {
        drop(out);
        crate::progress(req, "steady");
        let mut samples = [0; 3];
        for sample in &mut samples[..2] {
            let start = std::time::Instant::now();
            let warm = session.run(ort::inputs![&input])?;
            *sample = start.elapsed().as_micros();
            drop(warm);
        }
        let start = std::time::Instant::now();
        out = session.run(ort::inputs![&input])?;
        samples[2] = start.elapsed().as_micros();
        samples.sort_unstable();
        steady = Some(samples[1]);
    }
    crate::progress(req, "output");
    let (_, alpha) = out[0].try_extract_tensor::<f32>()?;
    ensure!(
        alpha.len() == (x * y) as usize && alpha.iter().all(|a| a.is_finite()),
        "蒙版数据异常"
    );
    let mask = GrayImage::from_raw(
        x,
        y,
        alpha.iter().map(|a| (a * 255.).round() as u8).collect(),
    )
    .context("蒙版尺寸异常")?;
    for (p, m) in src.pixels_mut().zip(resize(&mask, w, h, Triangle).pixels()) {
        p[3] = ((p[3] as u16 * m[0] as u16 + 127) / 255) as u8;
    }
    src.save_with_format(
        req["output"].as_str().context("缺少输出")?,
        image::ImageFormat::Png,
    )?;
    drop(out);
    let execution = if profile.is_some() {
        let events: Vec<Value> = serde_json::from_slice(&fs::read(session.end_profiling()?)?)?;
        placement(&events)
    } else if cfg!(feature = "directml") {
        "unknown"
    } else {
        "cpu"
    };
    Ok(finish(
        req,
        resident,
        serde_json::json!({"reused":reused,"inferenceUs":first.as_micros(),"execution":execution,"loadUs":load.as_micros(),"firstUs":first.as_micros(),"steadyUs":steady}),
    ))
}
fn finish(req: &Value, session: Resident, mut result: Value) -> Value {
    result["memory"] = crate::metrics::memory();
    if !session.key.is_empty() {
        SLOT.with(|slot| slot.replace(Some(session)));
        return result;
    }
    if req["op"] == "benchmark" {
        crate::progress(req, "release");
        result["beforeRelease"] = crate::metrics::memory();
        let start = std::time::Instant::now();
        drop(session);
        result["releaseUs"] = serde_json::json!(start.elapsed().as_micros());
        result["afterRelease"] = crate::metrics::memory();
    }
    result
}
fn placement(events: &[Value]) -> &'static str {
    let providers: Vec<_> = events
        .iter()
        .filter_map(|e| e["args"]["provider"].as_str())
        .filter(|p| !p.is_empty())
        .collect();
    if !providers.contains(&"DmlExecutionProvider") {
        "unknown"
    } else if providers.iter().any(|p| *p != "DmlExecutionProvider") {
        "partial"
    } else {
        "directml"
    }
}
#[test]
fn mixed_execution_is_not_strict() {
    let event = |p| serde_json::json!({"args":{"provider":p}});
    assert_eq!(placement(&[]), "unknown");
    assert_eq!(
        placement(&[event("DmlExecutionProvider"), event("CPUExecutionProvider")]),
        "partial"
    );
}
pub fn builder(_mixed: bool) -> Result<ort::session::builder::SessionBuilder> {
    let b = Session::builder()?
        .with_intra_threads(4)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    #[cfg(feature = "directml")]
    let b = b
        .with_memory_pattern(false)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .with_parallel_execution(false)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .with_config_entry(
            "session.disable_cpu_ep_fallback",
            if _mixed { "0" } else { "1" },
        )
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .with_execution_providers([ort::ep::DirectML::default()
            .with_device_id(0)
            .build()
            .error_on_failure()])
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(b)
}
