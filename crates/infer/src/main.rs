use anyhow::{Context, Result, ensure};
use ort::{session::Session, value::Tensor};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    path::Path,
};

fn phonemes(root: &Path, text: &str) -> Result<Vec<i64>> {
    let tokens = fs::read_to_string(root.join("tokens.txt"))?;
    let ids: HashMap<_, _> = tokens
        .lines()
        .filter_map(|l| {
            let (a, b) = l.split_once(' ')?;
            Some((a, b.trim().parse::<i64>().ok()?))
        })
        .collect();
    let dictionary = fs::read_to_string(root.join("lexicon.txt"))?;
    let mut lex = HashMap::new();
    for line in dictionary.lines() {
        if let Some((word, phones)) = line.split_once(' ') {
            lex.insert(word, phones);
        }
    }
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
            .find_map(|i| lex.get(&s[..i]).map(|p| (i, *p)))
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
fn wav(audio: &[f32]) -> Result<Vec<u8>> {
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
    for x in [16u32, 65537, 8000, 16000, 1048578] {
        v.extend(x.to_le_bytes());
    }
    v.extend(b"data");
    v.extend(n.to_le_bytes());
    for x in audio {
        v.extend(((x.clamp(-1., 1.) * 32767.) as i16).to_le_bytes());
    }
    Ok(v)
}
fn main() -> Result<()> {
    let req: Value = serde_json::from_reader(io::stdin().lock())?;

    let root = Path::new(req["path"].as_str().context("缺少路径")?);
    let dll = std::env::current_exe()?.with_file_name(if cfg!(windows) {
        "onnxruntime.dll"
    } else {
        "libonnxruntime.so"
    });
    ort::init_from(dll)?.commit();
    if req["adapter"] == "modnet" {
        return matte(root, &req);
    }
    ensure!(req["adapter"] == "vits-zh", "未知模型适配器");
    let mut session = Session::builder()?
        .with_intra_threads(4)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .commit_from_file(root.join("vits-aishell3.int8.onnx"))?;
    let mut stdout = io::stdout().lock();
    for line in req["lines"].as_array().context("缺少台词")? {
        let text = line["text"].as_str().context("台词格式错误")?;
        ensure!(text.chars().count() <= 300, "每条台词最多 300 字，请拆分");
        let sid = line["voiceType"].as_u64().context("无效音色")?;
        ensure!(sid < 174, "本地音色 ID 应为 0–173");
        let speed = line["speed"].as_f64().unwrap_or(1.).clamp(0.25, 3.) as f32;
        let x = phonemes(root, text)?;
        let len = x.len();
        let output = session.run(ort::inputs![
            Tensor::from_array(([1, len], x))?,
            Tensor::from_array(([1], vec![len as i64]))?,
            Tensor::from_array(([1], vec![0.667f32]))?,
            Tensor::from_array(([1], vec![1f32 / speed]))?,
            Tensor::from_array(([1], vec![0.8f32]))?,
            Tensor::from_array(([1], vec![sid as i64]))?
        ])?;
        let bytes = wav(output[0].try_extract_tensor::<f32>()?.1)?;
        stdout.write_all(&(bytes.len() as u32).to_le_bytes())?;
        stdout.write_all(&bytes)?;
        stdout.flush()?;
    }
    Ok(())
}
fn matte(root: &Path, req: &Value) -> Result<()> {
    use image::{
        GrayImage,
        imageops::{FilterType::Triangle, resize},
    };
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
    let mut session = Session::builder()?
        .with_intra_threads(4)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .commit_from_file(root.join("model.onnx"))?;
    let out = session.run(ort::inputs![Tensor::from_array((
        [1, 3, y as usize, x as usize],
        data
    ))?])?;
    let (_, alpha) = out[0].try_extract_tensor::<f32>()?;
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
    Ok(())
}
