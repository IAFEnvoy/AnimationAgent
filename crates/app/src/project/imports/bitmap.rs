use super::*;
use image::{
    AnimationDecoder, ImageFormat,
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
    metadata::LoopCount,
};
pub(super) const STILL_IMAGE: &str = "图片";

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
// GIF stores extra repeats, unlike APNG/WebP, which store total plays.
// image's GIF API also conflates an absent loop extension with infinity.
fn gif_repeat(data: &[u8]) -> Option<u16> {
    fn block(data: &[u8]) -> Option<(&[u8], &[u8])> {
        let (&len, body) = data.split_first()?;
        body.split_at_checked(usize::from(len))
    }
    fn skip_blocks(mut data: &[u8]) -> Option<&[u8]> {
        loop {
            let (body, rest) = block(data)?;
            if body.is_empty() {
                return Some(rest);
            }
            data = rest;
        }
    }
    fn table_len(flags: u8) -> usize {
        if flags & 0x80 == 0 {
            0
        } else {
            3 << ((flags & 7) + 1)
        }
    }
    let mut blocks = data.get(13 + table_len(*data.get(10)?)..)?;
    loop {
        match blocks {
            [0x21, label, rest @ ..] => {
                if *label == 0xff
                    && let Some((b"NETSCAPE2.0" | b"ANIMEXTS1.0", mut data)) = block(rest)
                {
                    loop {
                        let (body, tail) = block(data)?;
                        match body {
                            [kind, lo, hi] if kind & 7 == 1 => {
                                return Some(u16::from_le_bytes([*lo, *hi]));
                            }
                            [] => {
                                blocks = tail;
                                break;
                            }
                            _ => data = tail,
                        }
                    }
                } else {
                    blocks = skip_blocks(rest)?;
                }
            }
            [0x2c, descriptor @ ..] => {
                blocks = skip_blocks(descriptor.get(10 + table_len(*descriptor.get(8)?)..)?)?;
            }
            _ => return None,
        }
    }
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
        total_plays: Option<NonZeroU32>,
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
        let index = self.items.len();
        let animated = frames.len() > 1;
        self.add(name, frames, origin)?;
        if animated && let Some(plays) = total_plays {
            self.finite_plays.insert(index, plays);
        }
        Ok(())
    }
    pub(super) fn bitmap(&mut self, name: String, data: &[u8]) -> Result<()> {
        dimensions(data)?;
        let c = Cursor::new(data);
        let plays = |count| match count {
            LoopCount::Finite(n) => Some(n),
            LoopCount::Infinite => None,
        };
        match image::guess_format(data)? {
            ImageFormat::Gif => {
                let total = match gif_repeat(data) {
                    Some(0) => None,
                    Some(repeats) => NonZeroU32::new(u32::from(repeats) + 1),
                    None => NonZeroU32::new(1),
                };
                return self.animation(name, GifDecoder::new(c)?, "GIF", total);
            }
            ImageFormat::Png => {
                let d = PngDecoder::new(c)?;
                if d.is_apng()? {
                    let d = d.apng()?;
                    let total = plays(d.loop_count());
                    return self.animation(name, d, "APNG", total);
                }
            }
            ImageFormat::WebP => {
                let d = WebPDecoder::new(c)?;
                if d.has_animation() {
                    let total = plays(d.loop_count());
                    return self.animation(name, d, "WebP", total);
                }
            }
            _ => {}
        }
        let pic = self.original(data)?;
        self.still(name, pic, STILL_IMAGE)
    }
}

#[cfg(test)]
pub(super) mod loop_tests {
    use super::*;
    use crate::{editor::create, render, timeline::evaluate};
    use image::codecs::gif::{GifEncoder, Repeat};

    pub(crate) fn gif(repeat: Option<Repeat>) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut bytes);
            if let Some(repeat) = repeat {
                enc.set_repeat(repeat)?;
            }
            for (red, ms) in [(20, 60), (80, 140)] {
                let buf = RgbaImage::from_pixel(2, 2, image::Rgba([red, 0, 0, 255]));
                enc.encode_frame(image::Frame::from_parts(
                    buf,
                    0,
                    0,
                    image::Delay::from_numer_denom_ms(ms, 1),
                ))?;
            }
        }
        Ok(bytes)
    }

    #[test]
    fn gif_loop_extension_and_scene_playback() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let input = dir.path().join("anim.gif");
        for (repeat, expected) in [
            (None, Some(1)),
            (Some(Repeat::Infinite), None),
            (Some(Repeat::Finite(2)), Some(3)),
            (Some(Repeat::Finite(u16::MAX)), Some(65536)),
        ] {
            fs::write(&input, gif(repeat)?)?;
            let batch = Batch::load(vec![input.clone()], false)?;
            assert_eq!(batch.total_plays(0).map(NonZeroU32::get), expected);
        }

        fs::write(&input, gif(Some(Repeat::Finite(1)))?)?;
        let batch = Batch::load(vec![input], false)?;
        let path = dir.path().join("loops.aaproj");
        create(&path)?;
        let mut doc = Document::open(&path)?;
        batch.commit(&mut doc, "prop", true, 10.)?;
        batch.commit(&mut doc, "expression", true, 10.)?;
        doc.save()?;
        let doc = Document::open(&path)?;
        let prop = &doc.p["assets"]["props"][0];
        let expression = doc.p["expressions"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap();
        assert_eq!(prop["aaLoopCount"], 2);
        assert_eq!(expression["aaLoopCount"], 2);
        for (time, index) in [
            (0., 0),
            (60., 1),
            (199., 1),
            (200., 0),
            (260., 1),
            (400., 1),
            (1000., 1),
        ] {
            let f = evaluate(doc.root(), &doc.p, doc.scene(), time, false);
            let o = f.objects.iter().find(|o| o["type"] == "prop").unwrap();
            assert_eq!(
                render::source(&doc.p, o, &f),
                prop["frames"][index]["url"].as_str().unwrap()
            );
            let mut o = f
                .objects
                .iter()
                .find(|o| o["type"] == "expression")
                .unwrap()
                .clone();
            o["_speaking"] = json!(true);
            o["_frameTime"] = json!(time);
            assert_eq!(
                render::source(&doc.p, &o, &f),
                expression["speakingFrames"][index]["url"].as_str().unwrap()
            );
        }
        Ok(())
    }

    #[test]
    fn finite_sampling_with_speed_change_and_track_fps() {
        let asset = json!({"aaLoopCount":2,"aaBaseFps":10,"frames":[{"aaDurationMs":60},{"aaDurationMs":140}]});
        let frames = asset["frames"].as_array().unwrap();
        for (time, fps, repeat, variable, index) in [
            (30., 20., true, true, 1),
            (100., 20., true, true, 0),
            (200., 20., true, true, 1),
            (100., 20., false, true, 1),
            (200., 10., true, false, 0),
            (400., 10., true, false, 1),
        ] {
            assert_eq!(
                render::animation_frame(&asset, frames, time, fps, repeat, variable),
                index
            );
        }
        assert_eq!(
            render::animation_frame(&json!({}), frames, 400., 10., true, true),
            0
        );
    }
}
