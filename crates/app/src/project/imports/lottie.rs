//! Rasterize self-contained Lottie compositions; never resolve external assets.
use super::*;
use rasterlottie::{Animation, RenderConfig, Renderer};
const LIMIT: usize = 4 * MB;

impl Batch {
    pub(super) fn json_asset(&mut self, path: &Path, bytes: &[u8]) -> Result<()> {
        ensure!(bytes.len() <= LIMIT, "JSON 超过 4 MiB");
        // Keep the atlas decoder's duplicate-key validation on the original bytes.
        let root: V = serde_json::from_slice(bytes)?;
        if root.get("frames").is_none() && root.get("layers").is_some() {
            self.lottie(stem(path), bytes)
        } else {
            self.atlas(path, bytes)
        }
    }

    pub(super) fn dot_lottie(&mut self, name: String, bytes: &[u8]) -> Result<()> {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
        ensure!(archive.len() <= 256, "dotLottie 条目过多");
        let mut entries = archive.file_names().filter(|s| {
            (s.starts_with("a/") || s.starts_with("animations/")) && s.ends_with(".json")
        });
        let entry = entries.next().context("dotLottie 缺少动画")?.to_owned();
        ensure!(entries.next().is_none(), "仅支持单动画 dotLottie");
        drop(entries);
        let mut data = Vec::new();
        archive
            .by_name(&entry)?
            .take((LIMIT + 1) as u64)
            .read_to_end(&mut data)?;
        self.lottie(name, &data)
    }

    fn lottie(&mut self, name: String, bytes: &[u8]) -> Result<()> {
        ensure!(bytes.len() <= LIMIT, "Lottie JSON 超过 4 MiB");
        let anim =
            Animation::from_json_str(std::str::from_utf8(bytes)?).context("Lottie 格式无效")?;
        let area = size(anim.width, anim.height)?;
        let span = anim.out_point - anim.in_point;
        ensure!(
            !anim.layers.is_empty()
                && (0.1..=240.).contains(&anim.frame_rate)
                && span > 0.
                && span <= MAX_FRAMES as f32,
            "Lottie 图层、帧率或时间范围无效"
        );
        let count = span.ceil() as usize;
        ensure!(
            self.count + count <= MAX_FRAMES && area <= (256 * MB - self.pixels) / count,
            "Lottie 帧数或总像素超限"
        );
        let prepared = Renderer::default()
            .prepare(&anim)
            .context("Lottie 含不支持的功能或资源")?;
        let mut frames = Vec::with_capacity(count);
        for i in 0..count {
            let output = prepared
                .render_frame(anim.in_point + i as f32, RenderConfig::default())
                .with_context(|| format!("Lottie 第 {} 帧绘制失败", i + 1))?;
            let img = RgbaImage::from_raw(anim.width, anim.height, output.pixels)
                .context("Lottie 帧尺寸错误")?;
            frames.push(Frame {
                image: self.png(img)?,
                ms: 1000. * (span - i as f32).min(1.) / anim.frame_rate,
            });
        }
        self.add(name, frames, "Lottie")?;
        self.notices
            .push("Lottie 已按源帧率栅格化，未保留可编辑矢量、交互及播放设置。".into());
        Ok(())
    }
}
