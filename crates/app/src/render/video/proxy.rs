//! Disposable, uncropped RGBA samples on the decoder's existing time grid.
use image::RgbaImage;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const EDGE: u32 = 960;
use crate::engine::video_cache::{self, BUDGET};

// Only Worker::spawn in render/preview.rs opts in. Unknown callers (including
// still renders and headless jobs) must fail closed to original quality.
pub(super) fn enabled(sequential: bool, worker: Option<&str>) -> bool {
    !sequential && worker == Some("feedback-preview")
}

pub(super) fn revision(path: &Path) -> io::Result<String> {
    let meta = path.metadata()?;
    let mut hash = Sha256::new();
    hash.update(path.as_os_str().as_encoded_bytes());
    hash.update(meta.len().to_le_bytes());
    hash.update(
        meta.modified()?
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos()
            .to_le_bytes(),
    );
    if let Ok(created) = meta
        .created()
        .and_then(|t| t.duration_since(UNIX_EPOCH).map_err(io::Error::other))
    {
        hash.update(created.as_nanos().to_le_bytes());
    }
    Ok(format!("{:x}", hash.finalize()))
}

pub(super) fn dimensions(w: u32, h: u32) -> Option<[u32; 2]> {
    let edge = w.max(h);
    (edge > EDGE).then(|| [w, h].map(|v| ((v * EDGE + edge / 2) / edge).max(1)))
}

// Average in premultiplied space, return straight RGBA for upload and hit tests.
fn shrink(src: &RgbaImage, [w, h]: [u32; 2]) -> RgbaImage {
    let (sw, sh) = src.dimensions();
    RgbaImage::from_fn(w, h, |x, y| {
        let mut sum = [0u32; 4];
        let mut count = 0;
        for sy in y * sh / h..(y + 1) * sh / h {
            for sx in x * sw / w..(x + 1) * sw / w {
                let [r, g, b, a] = src.get_pixel(sx, sy).0.map(u32::from);
                sum[0] += r * a;
                sum[1] += g * a;
                sum[2] += b * a;
                sum[3] += a;
                count += 1;
            }
        }
        let a = sum[3];
        let channel = |c: u32| ((c + a / 2) / a.max(1)) as u8;
        image::Rgba([
            channel(sum[0]),
            channel(sum[1]),
            channel(sum[2]),
            ((a + count / 2) / count) as u8,
        ])
    })
}

pub(super) struct Sample {
    size: [u32; 2],
    file: Option<PathBuf>,
}
impl Sample {
    pub(super) fn new(size: [u32; 2], revision: Option<&str>, index: u64) -> Self {
        let file = revision.and_then(|key| {
            let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
                .join("AnimationAgent/cache/video-rgba-v1");
            Some(dir.join(format!("{key}-{index}-{}x{}.aavp", size[0], size[1])))
        });
        Self { size, file }
    }
    pub(super) fn load(&self) -> Option<RgbaImage> {
        let result = self.read(self.file.as_ref()?);
        video_cache::record(result.is_some());
        result
    }
    fn read(&self, path: &Path) -> Option<RgbaImage> {
        let mut f = fs::File::open(path).ok()?;
        let [w, h] = self.size;
        let len = (w * h * 4) as usize;
        if f.metadata().ok()?.len() != len as u64 + 32 {
            return None;
        }
        let mut checksum = [0; 32];
        f.read_exact(&mut checksum).ok()?;
        let mut bytes = vec![0; len];
        f.read_exact(&mut bytes).ok()?;
        if checksum != <[u8; 32]>::from(Sha256::digest(&bytes)) {
            return None;
        }
        RgbaImage::from_raw(w, h, bytes)
    }
    pub(super) fn generate(&self, src: &RgbaImage) -> RgbaImage {
        let img = shrink(src, self.size);
        if let Some(path) = &self.file {
            let _ = store(path, img.as_raw());
        }
        img
    }
}
fn store(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(&Sha256::digest(bytes))?;
    tmp.write_all(bytes)?;
    tmp.persist(path)?;
    // Amortize directory scans over batches of writes across preview workers.
    use std::sync::atomic::{AtomicUsize, Ordering};
    static WRITES: AtomicUsize = AtomicUsize::new(0);
    if WRITES.fetch_add(1, Ordering::Relaxed) % 16 == 0 {
        prune(dir, BUDGET)?;
    }
    Ok(())
}
fn prune(dir: &Path, budget: u64) -> io::Result<()> {
    if video_cache::linked(&fs::symlink_metadata(dir)?) {
        return Ok(());
    }
    let mut files: Vec<_> = fs::read_dir(dir)?
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let m = e.metadata().ok()?;
            if !m.is_file()
                || video_cache::linked(&m)
                || !video_cache::owned(path.file_name()?.to_str()?)
            {
                return None;
            }
            Some((m.modified().ok()?, path, m.len()))
        })
        .collect();
    files.sort_unstable();
    let mut total = 0u64;
    for (_, path, len) in files.into_iter().rev() {
        total = total.saturating_add(len);
        if total > budget {
            let _ = fs::remove_file(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_playback_worker_uses_proxies() {
        assert!(enabled(false, Some("feedback-preview")));
        assert!(!enabled(true, Some("feedback-preview")));
        assert!(!enabled(false, None));
        assert!(!enabled(false, Some("export")));
        assert_eq!(dimensions(960, 540), None);
        assert_eq!(dimensions(3840, 2160), Some([960, 540]));
        assert_eq!(dimensions(1080, 1920), Some([540, 960]));
    }
    #[test]
    fn transparent_colors_do_not_bleed_into_proxy() {
        let src = RgbaImage::from_raw(
            4,
            1,
            vec![255, 0, 0, 0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0],
        )
        .unwrap();
        let output = shrink(&src, [2, 1]);
        assert_eq!(output.get_pixel(0, 0).0, [0, 0, 255, 128]);
        assert_eq!(output.get_pixel(1, 0).0, [0; 4]);
    }
    #[test]
    fn corrupt_samples_regenerate_and_pruning_spares_other_files() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(format!("{}-0-1x1.aavp", "b".repeat(64)));
        let unrelated = dir.path().join("test.aavp");
        fs::write(&unrelated, b"user")?;
        let original = dir.path().join("source.mov");
        fs::write(&original, b"old")?;
        let before = revision(&original)?;
        fs::write(&original, b"replacement")?;
        assert_ne!(before, revision(&original)?);
        let sample = Sample {
            file: Some(path.clone()),
            size: [1, 1],
        };
        let src = RgbaImage::from_pixel(2, 2, image::Rgba([2, 3, 4, 77]));
        let img = sample.generate(&src);
        assert_eq!(sample.load(), Some(img.clone()));
        fs::write(&path, [0; 36])?;
        assert!(sample.load().is_none());
        sample.generate(&src);
        assert_eq!(sample.load(), Some(img));
        fs::write(&path, [0; 3])?;
        assert!(sample.load().is_none());
        prune(dir.path(), 0)?;
        assert!(!path.exists());
        assert!(original.exists() && unrelated.exists());
        Ok(())
    }
}
