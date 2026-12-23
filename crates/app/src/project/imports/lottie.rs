//! In-memory Lottie import with confined image references.
mod composite;
mod resources;
#[cfg(test)]
mod tests;
use super::*;
use rasterlottie::{Animation, RenderConfig, Renderer};
use resources::Source;
const LIMIT: usize = 4 * MB;

impl Batch {
    pub(super) fn json_asset(&mut self, path: &Path, bytes: &[u8]) -> Result<()> {
        ensure!(bytes.len() <= LIMIT, "JSON 超过 4 MiB");
        // Keep the atlas decoder's duplicate-key validation on the original bytes.
        let root: V = serde_json::from_slice(bytes)?;
        if root.get("frames").is_none() && root.get("layers").is_some() {
            self.lottie(stem(path), bytes, &mut Source::Local(path))
        } else {
            self.atlas(path, bytes)
        }
    }

    fn lottie(&mut self, name: String, bytes: &[u8], source: &mut Source<'_>) -> Result<()> {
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
        // rasterlottie does not retain precomp layer w/h; keep the raw document
        // only while building the bounded composition tree.
        let plan = composite::Plan::new(&anim, source, &serde_json::from_slice(bytes)?)?;
        for note in &plan.notices {
            if !self.notices.contains(note) {
                self.notices.push(note.clone());
            }
        }
        let mut frames = Vec::with_capacity(count);
        for i in 0..count {
            let img = plan
                .frame(&anim, anim.in_point + i as f32)
                .with_context(|| format!("Lottie 第 {} 帧绘制失败", i + 1))?;
            frames.push(Frame {
                image: self.png(img)?,
                ms: 1000. * (span - i as f32).min(1.) / anim.frame_rate,
            });
        }
        self.add(name, frames, "Lottie")?;
        if !self.notices.iter().any(|n| n.starts_with("Lottie 已")) {
            self.notices
                .push("Lottie 已按源帧率栅格化，未保留可编辑矢量、交互及播放设置。".into());
        }
        Ok(())
    }
}
