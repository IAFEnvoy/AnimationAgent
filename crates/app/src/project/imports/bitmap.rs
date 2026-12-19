use super::*;
use image::{
    AnimationDecoder, ImageFormat,
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
};
pub(super) fn natural(p: &Path) -> Vec<(bool, usize, String)> {
    let s = p
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let mut out: Vec<(bool, usize, String)> = vec![];
    for c in s.chars() {
        let digit = c.is_ascii_digit();
        if out.last().is_none_or(|last| last.0 != digit) {
            out.push((digit, 0, String::new()));
        }
        out.last_mut().unwrap().2.push(c);
    }
    for (num, len, s) in &mut out {
        if *num {
            *s = s.trim_start_matches('0').to_owned();
            *len = s.len();
        }
    }
    out
}
pub(super) fn dimensions(data: &[u8]) -> Result<(u32, u32)> {
    let (w, h) = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()?
        .into_dimensions()?;
    size(w, h)?;
    Ok((w, h))
}
impl Batch {
    pub(super) fn original(&mut self, data: &[u8]) -> Result<Pic> {
        let (w, h) = dimensions(data)?;
        let ext = match image::guess_format(data)? {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg => "jpg",
            ImageFormat::WebP => "webp",
            _ => bail!("不支持的位图格式"),
        };
        image::load_from_memory(data)?;
        self.picture(w, h, data.to_owned(), ext)
    }
    fn animation<'a>(
        &mut self,
        name: String,
        decoder: impl AnimationDecoder<'a>,
        origin: &str,
    ) -> Result<()> {
        let mut frames = vec![];
        for f in decoder.into_frames() {
            ensure!(frames.len() + self.count < MAX_FRAMES, "帧数超限");
            let f = f?;
            let (n, d) = f.delay().numer_denom_ms();
            let ms = if n == 0 { 100. } else { n as f32 / d as f32 };
            frames.push(Frame {
                image: self.png(f.into_buffer())?,
                ms,
            });
        }
        self.add(name, frames, origin)
    }
    pub(super) fn bitmap(&mut self, name: String, data: &[u8]) -> Result<()> {
        dimensions(data)?;
        let c = Cursor::new(data);
        match image::guess_format(data)? {
            ImageFormat::Gif => return self.animation(name, GifDecoder::new(c)?, "GIF"),
            ImageFormat::Png => {
                let d = PngDecoder::new(c)?;
                if d.is_apng()? {
                    return self.animation(name, d.apng()?, "APNG");
                }
            }
            ImageFormat::WebP => {
                let d = WebPDecoder::new(c)?;
                if d.has_animation() {
                    return self.animation(name, d, "WebP");
                }
            }
            _ => {}
        }
        let pic = self.original(data)?;
        self.still(name, pic, "图片")
    }
}
