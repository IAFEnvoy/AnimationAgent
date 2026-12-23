use super::*;
use serde_json::json;
#[path = "rife.rs"]
mod rife;
#[path = "spectral.rs"]
mod spectral;
pub fn file(a: &str) -> Result<&'static str> {
    Ok(match a {
        "pose" | "rife" => "model.onnx",
        "gtcrn" => "gtcrn_simple.onnx",
        "kim" => "Kim_Vocal_2.onnx",
        "anime4x" => "realesrgan_anime6b.onnx",
        "wav2vec" => "model_int8.onnx",
        _ => anyhow::bail!("未知适配器"),
    })
}
pub(super) fn run(root: &Path, r: &Value) -> Result<Value> {
    let a = r["adapter"].as_str().context("adapter")?;
    let start = std::time::Instant::now();
    let (mut state, reused) = acquire(r, || {
        Ok(builder(false)?.commit_from_file(root.join(file(a)?))?)
    })?;
    let load = start.elapsed();
    let s = &mut state.session;
    let input = Path::new(r["input"].as_str().context("input")?);
    let output = r["output"].as_str().context("output")?;
    crate::progress(r, "infer");
    if a == "rife" {
        rife::run(s, input, output)?;
    } else if a == "pose" {
        use std::io::Read;
        let mut file = fs::File::open(input)?;
        let size = 192 * 192 * 3;
        let bytes = file.metadata()?.len() as usize;
        ensure!(
            bytes % size == 0 && (1..=1200).contains(&(bytes / size)),
            "姿态帧数无效"
        );
        let mut frames = vec![];
        let mut buf = vec![0; size];
        for _ in 0..bytes / size {
            file.read_exact(&mut buf)?;
            let out = s.run(ort::inputs![Tensor::from_array((
                [1, 192, 192, 3],
                buf.iter().map(|v| *v as i32).collect::<Vec<_>>()
            ))?])?;
            let (_, data) = out[0].try_extract_tensor::<f32>()?;
            ensure!(
                data.len() == 51 && data.iter().all(|x| x.is_finite()),
                "姿态输出无效"
            );
            frames.push(
                data.chunks_exact(3)
                    .map(|v| [v[1], v[0], v[2]])
                    .collect::<Vec<_>>(),
            );
        }
        fs::write(output, serde_json::to_vec(&frames)?)?;
    } else if a == "anime4x" {
        upscale(s, input, output)?
    } else {
        let max = if a == "kim" { 88200 } else { 16000 };
        ensure!(input.metadata()?.len() <= max * 120 * 4, "最长 120 秒");
        let data = fs::read(input)?;
        let x: Vec<_> = data
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        ensure!(
            x.len() >= max as usize / 10
                && x.iter().all(|v| v.is_finite())
                && x.iter().any(|v| v.abs() > 0.0001),
            "音频过短、静音或无效"
        );
        if a == "wav2vec" {
            let result = recognize(s, root, &x, r["target"].as_str().unwrap_or_default())?;
            fs::write(output, serde_json::to_vec(&result)?)?
        } else {
            let y = spectral::process(s, &x, a == "kim")?;
            ensure!(y.iter().all(|v| v.is_finite()), "音频输出无效");
            fs::write(
                output,
                y.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>(),
            )?
        }
    }
    Ok(finish(
        r,
        state,
        json!({"execution":"cpu","reused":reused,"loadUs":load.as_micros(),"inferenceUs":(start.elapsed()-load).as_micros()}),
    ))
}
pub(super) fn phones(d: &Dictionary, mut text: &str) -> Result<(Vec<i64>, Vec<i64>)> {
    let mut ids = vec![0, 0, 0];
    let mut tones = ids.clone();
    let mut words = 0;
    while let Some(c) = text.chars().next() {
        let mark = match c {
            '！' | '!' => "!",
            '？' | '?' => "?",
            '。' | '.' => ".",
            c if c.is_whitespace() || "，、；：…—“”‘’（）《》,;:".contains(c) => {
                ","
            }
            _ => "",
        };
        if !mark.is_empty() {
            ids.extend([d.ids[mark], 0]);
            tones.extend([0, 0]);
            text = &text[c.len_utf8()..];
            continue;
        }
        let (end, row) = text
            .char_indices()
            .take(16)
            .filter_map(|(i, c)| {
                let e = i + c.len_utf8();
                Some((e, d.lex.get(&text[..e])?))
            })
            .last()
            .with_context(|| format!("请将「{c}」改写为中文"))?;
        let parts: Vec<_> = row.split_whitespace().collect();
        let n = parts.len() / 2;
        ensure!(n > 0 && n * 2 == parts.len(), "词典格式错误");
        for i in 0..n {
            ids.extend([*d.ids.get(parts[i]).context("未知音素")?, 0]);
            tones.extend([parts[n + i].parse::<i64>()?, 0]);
        }
        words += 1;
        text = &text[end..];
    }
    ensure!(words > 0, "请输入中文台词");
    ids.extend([0, 0]);
    tones.extend([0, 0]);
    Ok((ids, tones))
}
fn upscale(s: &mut Session, input: &Path, output: &str) -> Result<()> {
    use image::{
        RgbaImage,
        imageops::{FilterType, resize},
    };
    let reader = image::ImageReader::open(input)?.with_guessed_format()?;
    let dec = reader.into_decoder()?;
    let (w, h) = image::ImageDecoder::dimensions(&dec);
    ensure!(
        w > 0 && h > 0 && w as u64 * h as u64 <= 2_100_000,
        "超分输入最多 210 万像素"
    );
    let src = image::DynamicImage::from_decoder(dec)?.into_rgba8();
    let mut dst: RgbaImage = resize(&src, w * 4, h * 4, FilterType::Triangle);
    for y in (0..h).step_by(128) {
        for x in (0..w).step_by(128) {
            let (l, t) = (x.saturating_sub(12), y.saturating_sub(12));
            let (a, b) = ((w.min(x + 140) - l) as usize, (h.min(y + 140) - t) as usize);
            let mut v = vec![0f32; a * b * 3];
            for j in 0..b {
                for i in 0..a {
                    for k in 0..3 {
                        v[k * a * b + j * a + i] =
                            src[(l + i as u32, t + j as u32)][k] as f32 / 255.;
                    }
                }
            }
            let o = s.run(ort::inputs![Tensor::from_array(([1, 3, b, a], v))?])?;
            let (shape, p) = o[0].try_extract_tensor::<f32>()?;
            ensure!(
                shape[..] == [1, 3, 4 * b as i64, 4 * a as i64],
                "超分输出尺寸错误"
            );
            for j in y * 4..h.min(y + 128) * 4 {
                for i in x * 4..w.min(x + 128) * 4 {
                    for k in 0..3 {
                        dst[(i, j)][k] = (p
                            [k * a * b * 16 + (j - t * 4) as usize * a * 4 + (i - l * 4) as usize]
                            * 255.)
                            .round() as u8;
                    }
                }
            }
        }
    }
    dst.save_with_format(output, image::ImageFormat::Png)?;
    Ok(())
}
// CTC states alternate between blanks and reference symbols. Equal adjacent symbols require a blank.
fn align(logits: &[f32], width: usize, labels: &[usize]) -> Result<Vec<(usize, usize)>> {
    let n = labels.len() * 2 + 1;
    let frames = logits.len() / width;
    ensure!(
        n > 1 && labels.len() <= frames && labels.len() <= 1500,
        "台词长于音频或为空"
    );
    let mut trace = vec![0u8; n * frames];
    let mut prev = vec![f32::NEG_INFINITY; n];
    prev[0] = 0.;
    let mut next = prev.clone();
    for (t, row) in logits.chunks_exact(width).enumerate() {
        for j in 0..n {
            let id = if j % 2 == 0 { 0 } else { labels[j / 2] };
            let mut k = j;
            if j > 0 && prev[j - 1] > prev[k] {
                k = j - 1
            }
            if j >= 3 && id != 0 && id != labels[j / 2 - 1] && prev[j - 2] > prev[k] {
                k = j - 2
            }
            next[j] = prev[k] + row[id];
            trace[t * n + j] = (j - k) as u8;
        }
        std::mem::swap(&mut prev, &mut next);
    }
    let mut j = if prev[n - 1] > prev[n - 2] {
        n - 1
    } else {
        n - 2
    };
    ensure!(prev[j].is_finite(), "台词无法与音频对齐");
    let mut ranges = vec![(frames, 0); labels.len()];
    for t in (0..frames).rev() {
        if j % 2 == 1 {
            let r = &mut ranges[j / 2];
            r.0 = t;
            r.1 = r.1.max(t + 1)
        }
        j -= trace[t * n + j] as usize;
    }
    Ok(ranges)
}
fn recognize(s: &mut Session, root: &Path, x: &[f32], target: &str) -> Result<Value> {
    let vocab: HashMap<String, usize> =
        serde_json::from_slice(&fs::read(root.join("vocab.json"))?)?;
    let width = vocab.len();
    ensure!(
        width == 3503 && vocab.get("<pad>") == Some(&0) && vocab.values().all(|i| *i < width),
        "词表不匹配"
    );
    let mut logits = Vec::new();
    let mut times = vec![0];
    let mut offset = 0;
    while offset < x.len() {
        let end = if x.len() - offset <= 16 * 16000 {
            x.len()
        } else {
            offset + 15 * 16000
        };
        let samples = &x[offset..end];
        let len = samples.len();
        let mean = samples.iter().sum::<f32>() / len as f32;
        let std =
            (samples.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / len as f32 + 1e-7).sqrt();
        let input = Tensor::from_array((
            [1, len],
            samples.iter().map(|v| (v - mean) / std).collect::<Vec<_>>(),
        ))?;
        let out = if s.inputs().len() == 2 {
            s.run(ort::inputs![
                input,
                Tensor::from_array(([1, len], vec![1i64; len]))?
            ])?
        } else {
            s.run(ort::inputs![input])?
        };
        let (shape, p) = out[0].try_extract_tensor::<f32>()?;
        ensure!(
            shape.len() == 3
                && shape[2] == width as i64
                && !p.is_empty()
                && p.iter().all(|v| v.is_finite()),
            "识别输出无效"
        );
        let count = p.len() / width;
        times.extend((1..=count).map(|i| (offset + i * len / count) / 16));
        logits.extend_from_slice(p);
        offset = end;
    }
    let mut marks = vec![];
    let mut text = target.to_owned();
    if !target.is_empty() {
        let labels = target
            .chars()
            .map(|c| {
                vocab
                    .get(&c.to_string())
                    .copied()
                    .filter(|i| *i > 3)
                    .with_context(|| format!("词表不支持「{c}」，请改为简体中文"))
            })
            .collect::<Result<Vec<_>>>()?;
        for (c, (i, j)) in target.chars().zip(align(&logits, width, &labels)?) {
            marks.push(json!({"text":c,"startMs":times[i],"endMs":times[j]}));
        }
    } else {
        let mut tokens = vec![""; width];
        for (k, i) in &vocab {
            if *i > 3 && k != "|" {
                tokens[*i] = k
            }
        }
        let mut prev = 0;
        for (i, row) in logits.chunks_exact(width).enumerate() {
            let id = row
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap()
                .0;
            if !tokens[id].is_empty() {
                if prev == id {
                    marks.last_mut().unwrap()["endMs"] = json!(times[i + 1]);
                } else {
                    text.push_str(tokens[id]);
                    marks.push(json!({"text":tokens[id],"startMs":times[i],"endMs":times[i+1]}));
                }
            }
            prev = id;
        }
    }
    ensure!(!marks.is_empty(), "未识别到中文语音");
    // CTC emits short peaks, not phoneme boundaries. Extend into nearby blank frames
    // for subtitle display, leaving pauses and never crossing a neighbouring peak.
    let mut previous = 0;
    for i in 0..marks.len() {
        let a = marks[i]["startMs"].as_u64().unwrap();
        let b = marks[i]["endMs"].as_u64().unwrap();
        let left = if i == 0 { 0 } else { (previous + a) / 2 };
        let right = marks.get(i + 1).map_or(x.len() as u64 / 16, |m| {
            (b + m["startMs"].as_u64().unwrap()) / 2
        });
        marks[i]["startMs"] = json!(left.max(a.saturating_sub(65)));
        marks[i]["endMs"] = json!(right.min(b + 85));
        previous = b;
    }
    Ok(json!({"text":text,"characters":marks}))
}
#[test]
fn repeated() {
    assert_eq!(
        align(&[0., 4., 4., 0., 0., 4.], 2, &[1, 1]).unwrap(),
        [(0, 1), (2, 3)]
    );
    assert!(align(&[0., 4., 0., 4.], 2, &[1, 1]).is_err());
}
