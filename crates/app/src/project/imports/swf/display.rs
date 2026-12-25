use super::*;
use image::Pixel;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Placement {
    id: u16,
    offset: (i64, i64),
    clip: Option<u16>,
    start: usize,
}

pub(super) type Display = BTreeMap<u16, Placement>;

#[derive(Default)]
pub(super) struct Timeline {
    display: Display,
    pub(super) frames: Vec<Display>,
    pub(super) entries: usize,
}

pub(super) fn tag<'a>(raw: &mut &'a [u8]) -> Result<(u16, &'a [u8])> {
    let head = word(raw)?;
    *raw = &raw[2..];
    let mut len = usize::from(head & 63);
    if len == 63 {
        len = long(raw)?;
        *raw = &raw[4..];
    }
    let (body, rest) = raw.split_at_checked(len).context("截断的 SWF 标签")?;
    *raw = rest;
    Ok((head >> 6, body))
}

fn matrix(bytes: &[u8]) -> Result<((i64, i64), usize)> {
    let mut bits = Bits { bytes, pos: 0 };
    if bits.read(1)? != 0 {
        ensure!(bits.pair()? == (65536, 65536), "SWF 放置缩放未支持");
    }
    if bits.read(1)? != 0 {
        ensure!(bits.pair()? == (0, 0), "SWF 放置旋转或倾斜未支持");
    }
    let (x, y) = bits.pair()?;
    ensure!(x % 20 == 0 && y % 20 == 0, "SWF 放置仅支持整像素平移");
    Ok(((x / 20, y / 20), bits.pos.div_ceil(8)))
}

impl Timeline {
    pub(super) fn sprite(bytes: &[u8]) -> Result<(Self, usize)> {
        let count = usize::from(word(bytes)?);
        ensure!((1..=MAX_FRAMES).contains(&count), "SWF 精灵帧数超限");
        let mut bytes = &bytes[2..];
        let mut timeline = Self::default();
        let mut labels = 0;
        loop {
            let (kind, bytes) = tag(&mut bytes)?;
            match kind {
                0 => break,
                43 => labels += 1,
                _ => timeline.control(kind, bytes, count)?,
            }
        }
        ensure!(timeline.frames.len() == count, "SWF 精灵帧数不符");
        Ok((timeline, labels))
    }

    pub(super) fn control(&mut self, tag: u16, body: &[u8], total: usize) -> Result<()> {
        match tag {
            1 => {
                self.entries += self.display.len();
                ensure!(
                    self.entries <= 16384 && self.frames.len() < total,
                    "SWF 显示列表或帧数超限"
                );
                self.frames.push(self.display.clone());
            }
            26 | 70 => {
                let (&flags, mut body) = body.split_first().context("SWF 放置截断")?;
                if tag == 70 {
                    let (&extra, rest) = body.split_first().context("SWF 放置截断")?;
                    ensure!(extra == 0, "SWF 滤镜、混合及其他扩展放置属性未支持");
                    body = rest;
                }
                ensure!(flags & 0x88 == 0, "SWF 放置颜色变换或剪辑动作未支持");
                let depth = word(body)?;
                body = &body[2..];
                let old = self.display.get(&depth).copied().filter(|_| flags & 1 != 0);
                ensure!(old.is_some() || flags & 2 != 0, "SWF 放置缺少角色引用");
                let mut item = old.unwrap_or(Placement {
                    id: 0,
                    offset: (0, 0),
                    clip: None,
                    start: self.frames.len(),
                });
                if flags & 2 != 0 {
                    item.id = word(body)?;
                    item.start = self.frames.len();
                    body = &body[2..];
                }
                if flags & 4 != 0 {
                    let (offset, bytes) = matrix(body)?;
                    item.offset = offset;
                    body = &body[bytes..];
                }
                if flags & 16 != 0 {
                    word(body)?; // Ratio applies to morphs, which are rejected at definition.
                    body = &body[2..];
                }
                if flags & 32 != 0 {
                    let end = body
                        .iter()
                        .position(|&b| b == 0)
                        .context("SWF 实例名截断")?;
                    body = &body[end + 1..];
                }
                if flags & 64 != 0 {
                    let clip = word(body)?;
                    ensure!(clip > depth, "SWF 蒙版深度范围无效");
                    item.clip = Some(clip);
                    body = &body[2..];
                }
                ensure!(body.is_empty(), "SWF 放置尾部数据未支持");
                self.display.insert(depth, item);
                ensure!(self.display.len() <= 256, "SWF 显示层过多");
            }
            28 => {
                ensure!(body.len() == 2, "SWF 移除标签长度无效");
                self.display.remove(&word(body)?);
            }
            12 | 59 | 82 => bail!("SWF 含动作标签 {tag}，未执行脚本"),
            _ => bail!("SWF 标签 {tag} 未支持，支持位图填充、位图显示列表与嵌套精灵"),
        }
        Ok(())
    }
}

pub(super) fn render(
    batch: &mut Batch,
    timeline: &Timeline,
    pictures: &HashMap<u16, Pic>,
    sprites: &HashMap<u16, Timeline>,
    raw: &[u8],
    fps: f32,
) -> Result<(Vec<Frame>, bool)> {
    let stage = timeline.frames.iter().any(|frame| {
        frame.len() != 1
            || frame
                .values()
                .any(|p| p.offset != (0, 0) || p.clip.is_some() || sprites.contains_key(&p.id))
    });
    let mut frames: Vec<Frame> = Vec::new();
    let mut previous = None;
    let mut renderer = stage
        .then(|| Stage::new(raw, pictures, sprites))
        .transpose()?;
    for (t, display) in timeline.frames.iter().enumerate() {
        let pic = if let Some(renderer) = &mut renderer {
            let mut image = RgbaImage::new(renderer.w, renderer.h);
            renderer.draw(display, t, renderer.origin, 0, &mut image)?;
            if previous.as_ref() == Some(&image) {
                frames.last().unwrap().image.clone()
            } else {
                let pic = batch.png(image.clone())?;
                previous = Some(image);
                pic
            }
        } else {
            pictures
                .get(&display.values().next().context("SWF 空白帧")?.id)
                .context("帧引用的位图不存在")?
                .clone()
        };
        if let Some(last) = frames.last_mut()
            && Arc::ptr_eq(&last.image, &pic)
        {
            last.ms += 1000. / fps;
        } else {
            frames.push(Frame {
                image: pic,
                ms: 1000. / fps,
            });
        }
    }
    Ok((frames, stage))
}

struct Stage<'a> {
    w: u32,
    h: u32,
    origin: (i64, i64),
    pictures: &'a HashMap<u16, Pic>,
    sprites: &'a HashMap<u16, Timeline>,
    decoded: HashMap<u16, RgbaImage>,
    cached: usize,
    work: usize,
}

impl<'a> Stage<'a> {
    fn new(
        raw: &[u8],
        pictures: &'a HashMap<u16, Pic>,
        sprites: &'a HashMap<u16, Timeline>,
    ) -> Result<Self> {
        let mut bits = Bits { bytes: raw, pos: 0 };
        let n = bits.read(5)? as usize;
        ensure!(n > 0, "复杂 SWF 缺少舞台尺寸");
        let mut coordinate = || Ok::<_, anyhow::Error>((bits.read(n)? << (64 - n)) >> (64 - n));
        let (left, right, top, bottom) =
            (coordinate()?, coordinate()?, coordinate()?, coordinate()?);
        let (left, top) = (left.div_euclid(20), top.div_euclid(20));
        let w = u32::try_from((right + 19).div_euclid(20) - left)?;
        let h = u32::try_from((bottom + 19).div_euclid(20) - top)?;
        ensure!(size(w, h)? <= 4 * MB, "复杂 SWF 舞台像素超限");
        Ok(Self {
            w,
            h,
            origin: (-left, -top),
            pictures,
            sprites,
            decoded: HashMap::new(),
            cached: 0,
            work: 0,
        })
    }

    fn draw(
        &mut self,
        display: &Display,
        t: usize,
        origin: (i64, i64),
        depth: usize,
        dst: &mut RgbaImage,
    ) -> Result<()> {
        ensure!(depth <= 12, "SWF 精灵循环或嵌套过深");
        self.work += size(self.w, self.h)?;
        ensure!(self.work <= 128 * MB, "SWF 舞台合成工作量超限");
        let mut masks: Vec<(u16, RgbaImage)> = Vec::new();
        for (&z, placement) in display {
            self.work += size(self.w, self.h)?;
            ensure!(self.work <= 128 * MB, "SWF 舞台合成工作量超限");
            masks.retain(|(end, _)| *end >= z);
            let (dx, dy) = (origin.0 + placement.offset.0, origin.1 + placement.offset.1);
            let mut layer = RgbaImage::new(self.w, self.h);
            let sprites = self.sprites;
            if let Some(sprite) = sprites.get(&placement.id) {
                let age = t - placement.start;
                let frame = age % sprite.frames.len();
                self.draw(
                    &sprite.frames[frame],
                    frame,
                    (dx, dy),
                    depth + 1,
                    &mut layer,
                )?;
            } else {
                if let std::collections::hash_map::Entry::Vacant(entry) =
                    self.decoded.entry(placement.id)
                {
                    let pic = self
                        .pictures
                        .get(&placement.id)
                        .context("SWF 引用了未知角色")?;
                    self.cached += size(pic.size[0], pic.size[1])?;
                    ensure!(self.cached <= 32 * MB, "SWF 已解码位图超限");
                    entry.insert(image::load_from_memory(&pic.bytes)?.into_rgba8());
                }
                image::imageops::overlay(&mut layer, &self.decoded[&placement.id], dx, dy);
            }
            if let Some(end) = placement.clip {
                ensure!(
                    masks.len() < 8
                        && (masks.len() + 1) * self.w as usize * self.h as usize <= 8 * MB,
                    "SWF 同时生效的深度蒙版超限"
                );
                masks.push((end, layer));
            } else {
                for (_, mask) in &masks {
                    for (p, m) in layer.pixels_mut().zip(mask.pixels()) {
                        p[3] = ((u16::from(p[3]) * u16::from(m[3]) + 127) / 255) as u8;
                    }
                }
                for (target, p) in dst.pixels_mut().zip(layer.pixels()) {
                    target.blend(p);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitmap_clip_depth_masks_sprite_without_affecting_higher_depth() -> Result<()> {
        let mut batch = Batch::default();
        let mask = RgbaImage::from_fn(2, 1, |x, _| {
            image::Rgba([255, 255, 255, if x == 0 { 128 } else { 0 }])
        });
        let red = RgbaImage::from_pixel(2, 1, image::Rgba([255, 0, 0, 255]));
        let pictures = HashMap::from([(1, batch.png(mask)?), (2, batch.png(red)?)]);
        let mut child = Timeline::default();
        child.control(26, &[2, 1, 0, 2, 0], 1)?;
        child.control(1, &[], 1)?;
        let sprites = HashMap::from([(3, child)]);
        let mut root = Timeline::default();
        root.control(26, &[66, 1, 0, 1, 0, 2, 0], 2)?;
        root.control(26, &[2, 2, 0, 3, 0], 2)?;
        root.control(1, &[], 2)?;
        root.control(26, &[2, 3, 0, 2, 0], 2)?;
        root.control(1, &[], 2)?;
        let mut stage = Stage {
            w: 2,
            h: 1,
            origin: (0, 0),
            pictures: &pictures,
            sprites: &sprites,
            decoded: HashMap::new(),
            cached: 0,
            work: 0,
        };
        for (frame, expected) in [[128, 0], [255, 255]].into_iter().enumerate() {
            let mut out = RgbaImage::new(2, 1);
            stage.draw(&root.frames[frame], frame, (0, 0), 0, &mut out)?;
            assert_eq!([out[(0, 0)][3], out[(1, 0)][3]], expected);
        }
        assert!(root.control(26, &[66, 3, 0, 1, 0, 2, 0], 2).is_err());
        Ok(())
    }
}
