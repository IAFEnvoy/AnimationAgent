//! PSD v1 RGB/8 planar channels, raw and PackBits.
use super::*;
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (x, rest) = self.0.split_at_checked(n).context("截断的 PSD 数据")?;
        self.0 = rest;
        Ok(x)
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn short(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into()?))
    }
    fn int(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into()?))
    }
    fn block(&mut self) -> Result<Reader<'a>> {
        let n = self.int()? as usize;
        Ok(Reader(self.take(n)?))
    }
    fn plane(&mut self, w: usize, h: usize, mode: u16, lengths: &mut Reader) -> Result<Vec<u8>> {
        if mode == 0 {
            return Ok(self.take(w * h)?.to_vec());
        }
        ensure!(mode == 1, "PSD 仅支持原始或 RLE 通道");
        let mut out = Vec::with_capacity(w * h);
        for y in 1..=h {
            let mut row = Reader(self.take(lengths.short()? as usize)?);
            while !row.0.is_empty() {
                match row.byte()? {
                    128 => {}
                    n @ 0..=127 => out.extend_from_slice(row.take(n as usize + 1)?),
                    n => out.resize(out.len() + 257 - n as usize, row.byte()?),
                }
                ensure!(out.len() <= w * y, "PSD 行越界");
            }
            ensure!(out.len() == w * y, "PSD 行长度错误");
        }
        Ok(out)
    }
}
struct Record {
    name: String,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    channels: Vec<(i16, usize)>,
    blend: &'static str,
    alpha: f32,
    visible: bool,
    group: bool,
}
fn record(r: &mut Reader) -> Result<Record> {
    let y = r.int()? as i32;
    let x = r.int()? as i32;
    let h = (r.int()? as i32).checked_sub(y).context("高度越界")?;
    let w = (r.int()? as i32).checked_sub(x).context("宽度越界")?;
    ensure!(h >= 0 && w >= 0, "图层尺寸无效");
    let mut channels = vec![];
    let count = r.short()?;
    ensure!(count <= 64, "通道过多");
    for _ in 0..count {
        channels.push((r.short()? as i16, r.int()? as usize));
    }
    ensure!(r.take(4)? == b"8BIM", "PSD 图层签名无效");
    let blend = if r.take(4)? == b"mul " {
        "multiply"
    } else {
        "normal"
    };
    let alpha = r.byte()? as f32 / 255.;
    r.byte()?;
    let visible = r.byte()? & 2 == 0;
    r.byte()?;
    let mut extra = r.block()?;
    extra.block()?;
    extra.block()?;
    let len = extra.byte()? as usize;
    let bytes = extra.take(len)?;
    let mut name = std::str::from_utf8(bytes)
        .map(str::to_owned)
        .unwrap_or_else(|_| encoding_rs::GBK.decode(bytes).0.into_owned());
    extra.take((3 - len % 4) % 4)?;
    let mut group = false;
    while extra.0.len() >= 12 {
        if extra.take(4)? != b"8BIM" {
            break;
        }
        let key = extra.take(4)?;
        let mut data = extra.block()?;
        let odd = data.0.len() % 2;
        if key == b"luni" {
            let count = data.int()? as usize;
            ensure!(count <= 8192, "图层名过长");
            let units = data
                .take(count * 2)?
                .chunks_exact(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect::<Vec<_>>();
            name = String::from_utf16_lossy(&units)
                .trim_end_matches(char::from(0))
                .to_owned();
        }
        if key == b"lsct" || key == b"lsdk" {
            group = data.int()? != 0;
        }
        extra.take(odd)?;
    }
    Ok(Record {
        name,
        x,
        y,
        w: w as u32,
        h: h as u32,
        channels,
        blend,
        alpha,
        visible,
        group,
    })
}
impl Batch {
    pub(super) fn psd(&mut self, name: String, bytes: &[u8]) -> Result<()> {
        let mut r = Reader(bytes);
        ensure!(r.take(4)? == b"8BPS" && r.short()? == 1, "仅支持 PSD v1");
        r.take(6)?;
        let channels = r.short()?;
        let h = r.int()?;
        let w = r.int()?;
        size(w, h)?;
        ensure!(
            (3..=56).contains(&channels) && r.short()? == 8 && r.short()? == 3,
            "仅支持 8 位 RGB PSD"
        );
        r.block()?;
        r.block()?;
        let mut section = r.block()?;
        let start = self.items.len();
        if !section.0.is_empty() {
            let mut info = section.block()?;
            if !info.0.is_empty() {
                let count = (info.short()? as i16).unsigned_abs();
                ensure!(count <= 1024, "图层数超过 1024");
                let layers = (0..count)
                    .map(|_| record(&mut info))
                    .collect::<Result<Vec<_>>>()?;
                for layer in layers {
                    let usable = !layer.group
                        && layer.w != 0
                        && layer.h != 0
                        && [0, 1, 2]
                            .iter()
                            .all(|id| layer.channels.iter().any(|(c, _)| c == id));
                    if !usable {
                        for (_, len) in layer.channels {
                            info.take(len)?;
                        }
                        continue;
                    }
                    size(layer.w, layer.h)?;
                    let mut img = RgbaImage::from_pixel(layer.w, layer.h, image::Rgba([255; 4]));
                    for (id, len) in layer.channels {
                        let mut c = Reader(info.take(len)?);
                        if !(-1..=2).contains(&id) {
                            continue;
                        }
                        let mode = c.short()?;
                        let mut lengths =
                            Reader(c.take(if mode == 1 { layer.h as usize * 2 } else { 0 })?);
                        let data =
                            c.plane(layer.w as usize, layer.h as usize, mode, &mut lengths)?;
                        let channel = if id < 0 { 3 } else { id as usize };
                        for (p, x) in img.pixels_mut().zip(data) {
                            p[channel] = x;
                        }
                    }
                    let pic = self.png(img)?;
                    self.still(layer.name, pic, "PSD 图层")?;
                    self.items.last_mut().unwrap().layer = Some(Layer {
                        document: start,
                        title: name.clone(),
                        center: [
                            layer.x as f32 + (layer.w as f32 - w as f32) / 2.,
                            layer.y as f32 + (layer.h as f32 - h as f32) / 2.,
                        ],
                        alpha: layer.alpha,
                        blend: layer.blend.into(),
                        visible: layer.visible,
                    });
                }
            }
        }
        if self.items.len() == start {
            let mode = r.short()?;
            let mut lengths = Reader(r.take(if mode == 1 {
                2 * h as usize * channels as usize
            } else {
                0
            })?);
            let mut img = RgbaImage::from_pixel(w, h, image::Rgba([255; 4]));
            for channel in 0..channels.min(4) as usize {
                let data = r.plane(w as usize, h as usize, mode, &mut lengths)?;
                for (p, x) in img.pixels_mut().zip(data) {
                    p[channel] = x;
                }
            }
            let pic = self.png(img)?;
            self.still(name, pic, "PSD 合成图")?;
        } else {
            self.notices.push("PSD 保留像素层、位置、透明度、可见性和正片叠底。分组拍平，蒙版、图层样式及其他混合模式未还原。".into());
        }
        Ok(())
    }
}
