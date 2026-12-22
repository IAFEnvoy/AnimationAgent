//! Restricted bitmap timeline reader. No AVM, external references or script execution.
use super::*;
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
        let mut current = None;
        let mut shown = 0;
        let (mut backgrounds, mut labels) = (0usize, 0usize);
        let mut frames = Vec::<Frame>::new();
        while !r.is_empty() {
            let head = word(r)?;
            r = &r[2..];
            let mut l = (head & 63) as usize;
            if l == 63 {
                l = long(r)?;
                r = &r[4..];
            }
            let t = r.get(..l).context("截断的 SWF 标签")?;
            r = &r[l..];
            match head >> 6 {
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
                    if head >> 6 == 20 {
                        for px in data.chunks_exact_mut(4) {
                            px[0] = 255;
                        }
                    }
                    pictures.insert(id, self.argb(w, h, data)?);
                }
                21 | 35 => {
                    let id = word(t)?;
                    let (jpeg, alpha) = if head >> 6 == 35 {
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
                26 => {
                    ensure!(
                        t.len() >= 5 && matches!(t[0], 2 | 3 | 6 | 7),
                        "不支持复杂放置"
                    );
                    let depth = word(&t[1..])?;
                    let id = word(&t[3..])?;
                    ensure!(
                        current.is_none_or(|(d, _)| d == depth) && (t[0] & 4 == 0 || t[5..] == [0]),
                        "只支持单层原位切换"
                    );
                    current = Some((depth, id));
                }
                28 => {
                    current = None;
                }
                1 => {
                    let (_, id) = current.context("空白帧或不支持的显示列表")?;
                    let image = shapes
                        .get(&id)
                        .or_else(|| pictures.get(&id))
                        .context("帧引用的位图不存在")?;
                    shown += 1;
                    ensure!(shown <= total, "SWF 帧数不符");
                    if let Some(last) = frames.last_mut()
                        && Arc::ptr_eq(&last.image, image)
                    {
                        last.ms += 1000. / fps;
                    } else {
                        frames.push(Frame {
                            image: image.clone(),
                            ms: 1000. / fps,
                        });
                    }
                }
                tag => bail!("SWF 标签 {tag} 超出单层位图序列范围，未执行脚本"),
            }
        }
        ensure!(shown == total, "SWF 帧数不符");
        let segments = frames.len();
        let summary = format!(
            "SWF · {name} · {fps} fps · {shown} 帧 → {segments} 段（连续相同画面合并，保留时长）· 位图 {} 张 · 位图形状 {} 个",
            pictures.len(),
            shapes.len()
        );
        self.add(name, frames, "SWF")?;
        self.notices.push(summary);
        self.notices.push(format!("单层位图序列不保留舞台裁切和交互，仅支持整像素填充位移。忽略背景设置 {backgrounds} 处、帧标签 {labels} 处。"));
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
