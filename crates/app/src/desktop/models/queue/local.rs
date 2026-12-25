use super::*;
use anyhow::Context;
use std::{fs, path::Path, sync::atomic::AtomicBool};
use tempfile::NamedTempFile;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Job {
    pub(super) adapter: String,
    repo: String,
    revision: String,
    pub(super) input: PathBuf,
    pub(super) reference: String,
}
impl Job {
    pub(super) fn new(m: &Model, input: PathBuf, reference: String) -> Self {
        Self {
            adapter: m.adapter.clone(),
            repo: m.repo.clone(),
            revision: m.revision.clone(),
            input,
            reference,
        }
    }
}
impl Center {
    pub(in crate::desktop) fn rife_available(&self) -> bool {
        self.local_model("rife").is_some()
    }
    pub(in crate::desktop) fn enqueue_rife(
        &mut self,
        input: PathBuf,
        options: String,
    ) -> Result<()> {
        let m = self.local_model("rife").context("未绑定 RIFE 模型")?;
        let label = format!(
            "AI 补帧 · {}",
            input.file_name().unwrap_or_default().to_string_lossy()
        );
        let job = Job::new(m, input, options);
        self.queue.push(label, Work::Local(job));
        self.queue.open = true;
        Ok(())
    }

    pub(super) fn local_model(&self, key: &str) -> Option<&Model> {
        let repo = if key == "wav2vec" {
            self.recognition.strip_prefix("local:")?
        } else {
            self.enhancements.get(key)?
        };
        self.entries
            .iter()
            .flatten()
            .find(|m| m.adapter == key && m.repo == repo && self.installed_repos.contains(repo))
    }
    pub(super) fn project_buttons(&mut self, ui: &mut Ui, doc: &Document, image: bool) {
        let block = &doc.scene()["script"][doc.block];
        let obj = doc
            .selected()
            .map(|i| &doc.objs()[i])
            .unwrap_or(&Value::Null);
        let asset = crate::timeline::asset(&doc.p, obj);
        ui.horizontal_wrapped(|ui| {
            for (key, label, url, reference) in [
                ("anime4x", "选中图片 ×4", st(asset, "url"), ""),
                (
                    "gtcrn",
                    "本句降噪",
                    st(&block["ttsConfig"], "audioPath"),
                    "",
                ),
                (
                    "wav2vec",
                    "本句对齐",
                    st(&block["ttsConfig"], "audioPath"),
                    st(block, "text"),
                ),
                ("wav2vec", "转写选中音视频", st(asset, "url"), ""),
                ("kim", "分离选中音视频", st(asset, "url"), ""),
            ] {
                if image != (key == "anime4x")
                    || url.is_empty()
                    || label == "本句对齐" && reference.is_empty()
                {
                    continue;
                }
                if !label.starts_with("本句") {
                    let video = asset["type"] == "video";
                    let kind = st(obj, "type");
                    if image && (video || !matches!(kind, "prop" | "background"))
                        || !image && !video && kind != "audio"
                    {
                        continue;
                    }
                }
                if let Some(m) = self.local_model(key)
                    && ui
                        .button(label)
                        .on_hover_text("按完整源文件加入队列，结果需手动应用")
                        .clicked()
                {
                    match crate::render::resolve(doc.root(), url) {
                        Ok(input) => {
                            let job = Job {
                                adapter: key.into(),
                                repo: m.repo.clone(),
                                revision: m.revision.clone(),
                                input,
                                reference: reference.to_owned(),
                            };
                            self.queue
                                .push(format!("{label} · {url}"), Work::Local(job));
                        }
                        Err(e) => self.queue.warning = e.to_string(),
                    }
                    self.queue.open = true;
                }
            }
        });
    }
    pub(super) fn local_buttons(&mut self, ui: &mut Ui, image: bool) {
        ui.horizontal_wrapped(|ui| {
            for (key, name, hint) in [
                ("pose", "动作姿态识别", "单人视频 · 10 次/秒 · 最长 120 秒"),
                ("gtcrn", "录音降噪", "输出 16 kHz WAV"),
                (
                    "kim",
                    "人声分离",
                    "输出人声及伴奏 WAV，推理进程峰值约 2.6 GB",
                ),
                ("anime4x", "图片超分 ×4", "最多 210 万像素，保存为透明 PNG"),
            ] {
                if (image == (key == "anime4x"))
                    && self.local_model(key).is_some()
                    && ui
                        .button(format!("{name}…"))
                        .on_hover_text(format!(
                            "{hint}。添加到队列，按队列的本地结果目录设置生成副本。"
                        ))
                        .clicked()
                {
                    self.choose_local(key, name, String::new());
                }
            }
        });
    }
    pub(in crate::desktop::models) fn local_audio(&mut self, ui: &mut Ui) {
        if self.local_model("wav2vec").is_none() {
            ui.weak("请检查本地识别模型是否已安装");
            return;
        }
        ui.strong("本地中文识别 · 最长 120 秒");
        ui.add(
            egui::TextEdit::multiline(&mut self.reference)
                .desired_rows(2)
                .char_limit(3000)
                .hint_text("留空自动转写；粘贴对应的简体中文台词，按字强制对齐。"),
        );
        let name = if self.reference.trim().is_empty() {
            "中文转写"
        } else {
            "强制对齐"
        };
        if ui
            .button(format!("选择录音或视频 · {name}加入队列…"))
            .clicked()
            && self.choose_local("wav2vec", name, self.reference.trim().to_owned())
        {
            self.audio_open = false;
        }
    }
    fn choose_local(&mut self, key: &str, name: &str, reference: String) -> bool {
        let Some(m) = self.local_model(key) else {
            return false;
        };
        let picker = rfd::FileDialog::new();
        let input = if key == "pose" {
            picker.add_filter("单人视频", &["mp4", "mkv", "webm", "mov"])
        } else if key == "anime4x" {
            picker.add_filter("图片", &["png", "jpg", "jpeg", "webp"])
        } else {
            picker.set_title("选择音视频 · 最长 120 秒").add_filter(
                "音视频",
                &["wav", "mp3", "flac", "ogg", "mp4", "mkv", "mov", "webm"],
            )
        };
        let files = if key == "pose" || !reference.is_empty() {
            input.pick_file().map(|p| vec![p])
        } else {
            input
                .set_title("可多选 · 按选择结果顺序加入队列")
                .pick_files()
        };
        let Some(files) = files.filter(|v| !v.is_empty()) else {
            return false;
        };
        let m = m.clone();
        self.queue
            .pending
            .extend(files.into_iter().map(|input| Entry {
                name: format!(
                    "{name} · {}",
                    input.file_name().unwrap_or_default().to_string_lossy()
                ),
                work: Work::Local(Job::new(&m, input, reference.clone())),
            }));
        self.queue.persist();
        self.queue.open = true;
        true
    }
    pub(super) fn dispatch_local(&mut self, j: Job) {
        let Some(m) = self
            .local_model(&j.adapter)
            .filter(|m| m.repo == j.repo && m.revision == j.revision)
            .cloned()
        else {
            self.queue
                .finish(false, "模型绑定或版本已改变，请重新添加".into());
            return;
        };
        self.cancel = Default::default();
        self.stage = Default::default();
        let cancel = self.cancel.clone();
        let stage = self.stage.clone();
        let asr = j.adapter == "wav2vec";
        let output_dir = self.queue.output_dir.clone();
        let run = move || {
            if !asr && let Some(dir) = output_dir {
                ensure!(
                    dir.is_absolute() && dir.is_dir(),
                    "本地结果目录不可用，请重新选择：{}",
                    dir.display()
                );
                OUTPUT_DIR
                    .with(|slot| slot.set(dir))
                    .map_err(|_| anyhow::anyhow!("任务已设置输出目录"))?;
            }
            execute(&m, j, &cancel, &|v| *stage.lock().unwrap() = v.to_owned())
        };
        if asr {
            self.transcribing = Some(std::thread::spawn(move || match run()? {
                Output::Transcript(src) => Ok(src),
                _ => anyhow::bail!("未返回逐字结果"),
            }))
        } else {
            self.output_task = Some(std::thread::spawn(move || match run()? {
                Output::Files(msg) => Ok(msg),
                _ => anyhow::bail!("未生成文件"),
            }))
        }
    }
}
enum Output {
    Transcript(recording::Source),
    Files(Vec<PathBuf>),
}
pub(super) fn decode(path: &Path, cancel: &AtomicBool) -> Result<(Vec<f32>, u32)> {
    let mut pcm = vec![];
    let mut rate = 0;
    let mut consume = |data: &[f32], hz: u32| {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        ensure!(
            (8000..=192000).contains(&hz)
                && (rate == 0 || rate == hz)
                && pcm.len() + data.len() <= hz as usize * 240,
            "音频格式不支持或超过 120 秒"
        );
        rate = hz;
        pcm.extend_from_slice(data);
        Ok(())
    };
    if media::video::is_supported_path(path) {
        media::video::audio_window(
            &media::video_audio_executable()?,
            path,
            0.,
            Some(120100.),
            consume,
        )?
    } else {
        media::stream_decode(path, &mut consume)?
    }
    ensure!(rate > 0 && !pcm.is_empty() && pcm.len() % 2 == 0, "无音轨");
    Ok((pcm, rate))
}
// Integrate source samples over each output interval when downsampling.
fn resample(pcm: &[f32], hz: u32, stereo: bool) -> Vec<f32> {
    let rate = if stereo { 44100 } else { 16000 };
    let frames = pcm.len() / 2;
    let mut data = Vec::new();
    let step = hz as f64 / rate as f64;
    for i in 0..frames * rate / hz as usize {
        let a = i as f64 * step;
        let b = ((i + 1) as f64 * step).min(frames as f64);
        let mut pair = [0.; 2];
        for j in a.floor() as usize..b.ceil() as usize {
            let weight = ((b.min((j + 1) as f64) - a.max(j as f64)) / step) as f32;
            for k in 0..2 {
                pair[k] += pcm[j * 2 + k] * weight;
            }
        }
        if stereo {
            data.extend(pair)
        } else {
            data.push((pair[0] + pair[1]) * 0.5)
        }
    }
    data
}
// Each job owns a fresh worker thread. Nested publishers (including pose)
// share its destination without changing the source path or process cwd.
thread_local! {
    static OUTPUT_DIR: std::cell::OnceCell<PathBuf> = const { std::cell::OnceCell::new() };
}
pub(super) fn publish(src: &Path, suffix: &str, data: &[u8]) -> Result<PathBuf> {
    let destination = OUTPUT_DIR.with(|slot| slot.get().cloned());
    publish_in(src, suffix, data, destination.as_deref())
}
fn publish_in(
    src: &Path,
    suffix: &str,
    data: &[u8],
    destination: Option<&Path>,
) -> Result<PathBuf> {
    use std::io::Write;
    let dir = destination
        .or_else(|| src.parent())
        .context("缺少输出目录")?;
    let mut tmp = NamedTempFile::new_in(dir)
        .with_context(|| format!("无法写入结果目录：{}", dir.display()))?;
    tmp.write_all(data)?;
    tmp.flush()?;
    let stem = src.file_stem().context("文件名无效")?.to_string_lossy();
    for i in 0..1000 {
        let path = dir.join(if i == 0 {
            format!("{stem}-{suffix}")
        } else {
            format!("{stem}-{i}-{suffix}")
        });
        match tmp.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => tmp = e.file,
            Err(e) => return Err(e.error.into()),
        }
    }
    anyhow::bail!("同名文件过多")
}
fn execute(m: &Model, j: Job, cancel: &AtomicBool, progress: &dyn Fn(&str)) -> Result<Output> {
    execute_in(m, &m.dir()?, j, cancel, progress)
}

// Give the RGB-only network valid context outside the silhouette. The worker
// independently upsamples the original alpha channel and writes straight RGBA.
fn extend_transparent_rgb(rgba: &mut image::RgbaImage) -> bool {
    let width = rgba.width() as usize;
    let mut known: Vec<_> = rgba.pixels().map(|p| p[3] != 0).collect();
    if known.iter().all(|&v| v) {
        return false;
    }
    let mut pending = std::collections::VecDeque::new();
    pending.extend(
        known
            .iter()
            .enumerate()
            .filter_map(|(i, &v)| v.then_some(i)),
    );
    let data: &mut [u8] = rgba.as_mut();
    if pending.is_empty() {
        data.fill(0);
        return true;
    }
    while let Some(i) = pending.pop_front() {
        let col = i % width;
        let rgb = [data[4 * i], data[4 * i + 1], data[4 * i + 2]];
        let adjacent = [
            (col > 0).then(|| i - 1),
            (col + 1 < width).then_some(i + 1),
            i.checked_sub(width),
            (i + width < known.len()).then_some(i + width),
        ];
        for j in adjacent.into_iter().flatten() {
            if !known[j] {
                known[j] = true;
                data[4 * j..4 * j + 3].copy_from_slice(&rgb);
                pending.push_back(j);
            }
        }
    }
    true
}

fn prepare_upscale(path: &Path, scratch: &NamedTempFile) -> Result<((u32, u32), bool)> {
    use image::ImageDecoder;
    let decoder = image::ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()?;
    let (w, h) = decoder.dimensions();
    ensure!(
        w > 0 && h > 0 && u64::from(w) * u64::from(h) <= 2_100_000,
        "超分输入最多 210 万像素"
    );
    let mut staged = false;
    if decoder.color_type().has_alpha() {
        let mut rgba = image::DynamicImage::from_decoder(decoder)?.into_rgba8();
        staged = extend_transparent_rgb(&mut rgba);
        if staged {
            rgba.save_with_format(scratch.path(), image::ImageFormat::Png)?;
        }
    }
    Ok(((w * 4, h * 4), staged))
}

fn execute_in(
    m: &Model,
    dir: &Path,
    j: Job,
    cancel: &AtomicBool,
    progress: &dyn Fn(&str),
) -> Result<Output> {
    m.verify(dir)?;
    if m.adapter == "rife" {
        let dest = OUTPUT_DIR.with(|d| d.get().cloned());
        return Ok(Output::Files(vec![crate::desktop::interpolate::rife::run(
            m,
            dir,
            &j.input,
            dest.as_deref(),
            &j.reference,
            cancel,
            progress,
        )?]));
    }
    if m.adapter == "pose" {
        return Ok(Output::Files(vec![pose::extract(
            m, dir, &j.input, cancel, progress,
        )?]));
    }
    let raw = NamedTempFile::new()?;
    let out = NamedTempFile::new()?;
    let image = m.adapter == "anime4x";
    let stereo = m.adapter == "kim";
    let (image_size, staged_image) = if image {
        prepare_upscale(&j.input, &raw)?
    } else {
        ((0, 0), false)
    };
    let (pcm, hz) = if image {
        (vec![], 0)
    } else {
        decode(&j.input, cancel)?
    };
    let x = if image {
        vec![]
    } else {
        resample(&pcm, hz, stereo)
    };
    if !image {
        fs::write(
            raw.path(),
            x.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>(),
        )?
    }
    let target: String = j
        .reference
        .chars()
        .filter(|&c| recording::spoken(c))
        .collect();
    ensure!(
        j.reference.is_empty() || !target.is_empty(),
        "请输入有效台词"
    );
    resident::run(
        m,
        serde_json::json!({"op":"run","adapter":m.adapter,"path":dir,"input":if image && !staged_image{j.input.as_path()}else{raw.path()},"output":out.path(),"target":target}),
        cancel,
        progress,
    )?;
    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
    let data = fs::read(out.path())?;
    let path = match m.adapter.as_str() {
        "wav2vec" => {
            return Ok(Output::Transcript(recording::local_source(
                pcm,
                hz,
                serde_json::from_slice(&data)?,
                j.reference,
            )?));
        }
        "anime4x" => {
            ensure!(
                data.starts_with(b"\x89PNG\r\n\x1a\n")
                    && image::ImageReader::open(out.path())?
                        .with_guessed_format()?
                        .into_dimensions()?
                        == image_size,
                "超分 PNG 尺寸无效"
            );
            publish(&j.input, "4x.png", &data)?
        }
        "gtcrn" | "kim" => {
            ensure!(data.len() == x.len() * 4, "音频长度不匹配");
            let y: Vec<_> = data
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
                .collect();
            ensure!(y.iter().all(|v| v.is_finite()), "音频数据无效");
            if stereo {
                let backing: Vec<_> = x.iter().zip(&y).map(|(a, b)| a - b).collect();
                let voice = publish(&j.input, "人声.wav", &recording::wave(&y, 44100))?;
                let other = publish(&j.input, "伴奏.wav", &recording::wave(&backing, 44100))
                    .with_context(|| format!("人声已保存至 {}，伴奏保存失败", voice.display()))?;
                return Ok(Output::Files(vec![voice, other]));
            }
            let pair: Vec<_> = y.iter().flat_map(|v| [*v, *v]).collect();
            publish(&j.input, "降噪.wav", &recording::wave(&pair, 16000))?
        }
        _ => anyhow::bail!("未知任务"),
    };
    Ok(Output::Files(vec![path]))
}
#[test]
fn upscale_stages_clean_rgb_with_original_alpha_and_dimensions() -> Result<()> {
    use image::{Rgba, RgbaImage};
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("edge.png");
    let scratch = NamedTempFile::new()?;
    let mut pixels = RgbaImage::from_pixel(7, 5, Rgba([255, 0, 255, 0]));
    for y in 1..4 {
        for x in 1..6 {
            pixels.put_pixel(x, y, Rgba([8, 165, 220, if x == 1 { 32 } else { 255 }]));
        }
    }
    pixels.put_pixel(3, 2, Rgba([255, 0, 255, 0]));
    pixels.save(&source)?;
    assert_eq!(prepare_upscale(&source, &scratch)?, ((28, 20), true));
    let staged = image::ImageReader::open(scratch.path())?
        .with_guessed_format()?
        .decode()?
        .into_rgba8();
    assert_eq!(staged.dimensions(), pixels.dimensions());
    for (input, output) in pixels.pixels().zip(staged.pixels()) {
        assert_eq!(&output.0[..3], &[8, 165, 220]);
        assert_eq!(input[3], output[3]);
    }
    assert_eq!(image::open(&source)?.into_rgba8(), pixels);

    let mut empty = RgbaImage::from_pixel(3, 2, Rgba([10, 20, 30, 0]));
    assert!(extend_transparent_rgb(&mut empty));
    assert!(empty.as_raw().iter().all(|&b| b == 0));
    let mut opaque = RgbaImage::from_pixel(3, 2, Rgba([10, 20, 30, 255]));
    assert!(!extend_transparent_rgb(&mut opaque));
    assert_eq!(opaque[(0, 0)], Rgba([10, 20, 30, 255]));
    Ok(())
}

#[test]
fn preserves_sources() -> Result<()> {
    assert_eq!(resample(&[1.; 12], 48000, false), vec![1.; 2]);
    let dir = tempfile::tempdir()?;
    let p = dir.path().join("a.wav");
    let a = publish(&p, "降噪.wav", b"one")?;
    let b = publish(&p, "降噪.wav", b"two")?;
    assert_ne!(a, b);
    assert_eq!(fs::read(a)?, b"one");
    let output = tempfile::tempdir()?;
    let c = publish_in(&p, "降噪.wav", b"three", Some(output.path()))?;
    let d = publish_in(&p, "降噪.wav", b"four", Some(output.path()))?;
    assert_eq!(c.parent(), Some(output.path()));
    assert_ne!(c, d);
    assert_eq!(fs::read(c)?, b"three");
    Ok(())
}
#[test]
#[ignore = "AA_LOCAL_FIXTURES: model folders, speech.wav and in.png; needs release infer"]
fn real_local_jobs() -> Result<()> {
    let root = PathBuf::from(std::env::var("AA_LOCAL_FIXTURES")?);
    let tmp = tempfile::tempdir()?;
    let audio = tmp.path().join("台词.wav");
    let img = tmp.path().join("原图.png");
    fs::copy(root.join("speech.wav"), &audio)?;
    fs::copy(root.join("in.png"), &img)?;
    for (a, reference) in [
        ("wav2vec", ""),
        ("wav2vec", "你好，中国。"),
        ("gtcrn", ""),
        ("kim", ""),
        ("anime4x", ""),
    ] {
        let m = catalog()?.into_iter().find(|m| m.adapter == a).unwrap();
        let j = Job {
            adapter: a.into(),
            repo: m.repo.clone(),
            revision: m.revision.clone(),
            input: if a == "anime4x" {
                img.clone()
            } else {
                audio.clone()
            },
            reference: reference.into(),
        };
        match execute_in(&m, &root.join(a), j, &AtomicBool::new(false), &|_| {})? {
            Output::Transcript(src) => {
                assert!(!src.text.is_empty());
                if !reference.is_empty() {
                    assert_eq!(src.text, reference)
                }
                println!("{}", src.text)
            }
            Output::Files(files) => {
                for path in &files {
                    if a == "anime4x" {
                        let expected = image::image_dimensions(&img)?;
                        assert_eq!(
                            image::image_dimensions(path)?,
                            (expected.0 * 4, expected.1 * 4)
                        );
                    } else {
                        let (pcm, hz) = media::decode(Path::new(path))?;
                        let (src, rate) = media::decode(&audio)?;
                        assert!((pcm.len() as f64 / hz - src.len() as f64 / rate).abs() < 0.001);
                    }
                }
            }
        }
    }
    Ok(())
}
