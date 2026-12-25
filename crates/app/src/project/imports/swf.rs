//! Bitmap display lists and alpha clip depths. No script execution.
use super::*;
mod display;
fn word(b: &[u8]) -> Result<u16> {
    Ok(u16::from_le_bytes(
        b.get(..2).context("截断 SWF")?.try_into()?,
    ))
}
fn long(b: &[u8]) -> Result<usize> {
    Ok(u32::from_le_bytes(b.get(..4).context("截断 SWF")?.try_into()?) as usize)
}
fn rect(b: &[u8]) -> Result<usize> {
    Ok((5 + usize::from(b.first().context("缺少矩形")? >> 3) * 4).div_ceil(8))
}
impl Batch {
    pub(super) fn swf(&mut self, name: String, data: &[u8]) -> Result<()> {
        ensure!(data.len() >= 8, "无效 SWF");
        let len = long(&data[4..])?;
        ensure!((9..=128 * MB).contains(&len), "SWF 尺寸超限");
        let decoded;
        let raw = match &data[..3] {
            b"CWS" => {
                decoded = inflate(&data[8..], len - 8)?;
                &decoded[..]
            }
            b"FWS" if data.len() == len => &data[8..],
            _ => bail!("只支持 FWS/CWS 位图动画"),
        };
        let header = rect(raw)?;
        let mut r = raw.get(header..).context("缺少帧头")?;
        let fps = word(r)? as f32 / 256.;
        let total = usize::from(word(&r[2..])?);
        ensure!(fps > 0. && total <= MAX_FRAMES, "无效 SWF 帧率或帧数");
        r = &r[4..];
        let mut pictures = HashMap::new();
        let mut shapes = HashMap::new();
        let mut timeline = display::Timeline::default();
        let mut sprites = HashMap::new();
        let mut sprite_work = 0;
        let (mut backgrounds, mut labels) = (0usize, 0usize);
        while !r.is_empty() {
            let (tag, t) = display::tag(&mut r)?;
            match tag {
                0 => break,
                9 => backgrounds += 1,
                43 => labels += 1,
                69 | 86 | 77 => {}
                20 | 36 => {
                    let id = word(t)?;
                    ensure!(t.len() >= 7 && t[2] == 5, "SWF 无损位图仅支持 32 位格式");
                    let w = u32::from(word(&t[3..])?);
                    let h = u32::from(word(&t[5..])?);
                    let mut data = inflate(&t[7..], size(w, h)? * 4)?;
                    if tag == 20 {
                        for px in data.chunks_exact_mut(4) {
                            px[0] = 255;
                        }
                    }
                    pictures.insert(id, self.argb(w, h, data)?);
                }
                21 | 35 => {
                    let id = word(t)?;
                    let (jpeg, alpha) = if tag == 35 {
                        let off = long(&t[2..])? + 6;
                        (t.get(6..off).context("JPEG3 偏移无效")?, Some(&t[off..]))
                    } else {
                        (&t[2..], None)
                    };
                    let (w, h) = bitmap::dimensions(jpeg)?;
                    let mut im = image::load_from_memory(jpeg)?.into_rgba8();
                    if let Some(a) = alpha {
                        let a = inflate(a, size(w, h)?)?;
                        for (p, a) in im.pixels_mut().zip(a) {
                            p[3] = a;
                        }
                    }
                    pictures.insert(id, self.png(im)?);
                }
                2 | 22 | 32 => {
                    let id = word(t)?;
                    let fills = t.get(2 + rect(&t[2..])?..).context("形状截断")?;
                    let (key, dx, dy) = bitmap_fill(fills)?;
                    let source = pictures.get(&key).context("形状引用了未知位图")?;
                    let image = if dx == 0 && dy == 0 {
                        source.clone()
                    } else {
                        let src = image::load_from_memory(&source.bytes)?.into_rgba8();
                        let mut canvas = RgbaImage::new(src.width(), src.height());
                        image::imageops::overlay(&mut canvas, &src, dx, dy);
                        self.png(canvas)?
                    };
                    shapes.insert(id, image);
                }
                39 => {
                    let id = word(t)?;
                    ensure!(sprites.len() < 256, "SWF 精灵数超限");
                    let (sprite, notes) = display::Timeline::sprite(&t[2..])?;
                    sprite_work += sprite.frames.len() + sprite.entries;
                    ensure!(sprite_work <= 65536, "SWF 精灵时间线总量超限");
                    labels += notes;
                    ensure!(sprites.insert(id, sprite).is_none(), "SWF 精灵编号重复");
                }
                _ => timeline.control(tag, t, total)?,
            }
        }
        let shown = timeline.frames.len();
        ensure!(shown == total, "SWF 帧数不符");
        let shape_count = shapes.len();
        let picture_count = pictures.len();
        pictures.extend(shapes);
        let (frames, stage) = display::render(self, &timeline, &pictures, &sprites, raw, fps)?;
        let segments = frames.len();
        let summary = format!(
            "SWF · {name} · {fps} fps · {shown} 帧 → {segments} 段（连续相同画面合并，保留时长）· 位图 {picture_count} 张 · 位图形状 {shape_count} 个 · 精灵 {} 个",
            sprites.len()
        );
        self.add(name, frames, "SWF")?;
        self.notices.push(summary);
        let mode = if stage {
            "显示列表按舞台栅格化；深度蒙版使用位图透明度。"
        } else {
            "简单位图序列沿用素材尺寸。"
        };
        self.notices.push(format!("SWF：{mode} 位图填充形状以源位图范围近似，忽略形状轮廓和描边。忽略背景设置 {backgrounds} 处、帧标签 {labels} 处。"));
        Ok(())
    }
}

struct Bits<'a> {
    bytes: &'a [u8],
    pos: usize,
}
impl Bits<'_> {
    fn read(&mut self, n: usize) -> Result<i64> {
        let mut v = 0;
        for _ in 0..n {
            let byte = self.bytes.get(self.pos / 8).context("矩阵截断")?;
            v = (v << 1) | i64::from((byte >> (7 - self.pos % 8)) & 1);
            self.pos += 1;
        }
        Ok(v)
    }
    fn pair(&mut self) -> Result<(i64, i64)> {
        let n = self.read(5)? as usize;
        if n == 0 {
            return Ok((0, 0));
        }
        let sign = |v: i64| (v << (64 - n)) >> (64 - n);
        Ok((sign(self.read(n)?), sign(self.read(n)?)))
    }
}
fn bitmap_fill(fills: &[u8]) -> Result<(u16, i64, i64)> {
    let mut p = fills;
    let count = *p.first().context("无填充")?;
    p = &p[1..];
    let mut found = None;
    for _ in 0..count {
        ensure!(matches!(p, [0x40..=0x43, _, _, ..]), "仅支持位图填充");
        let id = word(&p[1..])?;
        let mut b = Bits {
            bytes: &p[3..],
            pos: 0,
        };
        let scale = if b.read(1)? != 0 {
            b.pair()?
        } else {
            (65536, 65536)
        };
        let rotate = if b.read(1)? != 0 { b.pair()? } else { (0, 0) };
        let (x, y) = b.pair()?;
        p = &p[3 + b.pos.div_ceil(8)..];
        // Animate emits a placeholder style (bitmap ID 65535) before a translated fill.
        if id != u16::MAX {
            ensure!(
                found.is_none()
                    && scale == (20 << 16, 20 << 16)
                    && rotate == (0, 0)
                    && x % 20 == 0
                    && y % 20 == 0,
                "仅支持单个位图和整像素位移"
            );
            found = Some((id, x / 20, y / 20));
        }
    }
    found.context("没有有效的位图填充")
}
