//! PSD v1 RGB/8 planar channels, raw and PackBits.
use super::*;
#[cfg(test)]
mod tests;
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
    blend: [u8; 4],
    clipped: bool,
    smart: bool,
    alpha: f32,
    visible: bool,
    group: u32,
    mask: Option<Mask>,
}
struct Mask {
    x: i64,
    y: i64,
    w: u32,
    h: u32,
    default: u8,
    flags: u8,
}
impl Mask {
    fn apply(&self, img: &mut RgbaImage, channel: &mut Reader) -> Result<()> {
        if self.flags & 2 != 0 {
            return Ok(());
        }
        let data = if self.w == 0 || self.h == 0 {
            vec![]
        } else {
            size(self.w, self.h)?;
            let mode = channel.short()?;
            let mut lengths =
                Reader(channel.take(if mode == 1 { self.h as usize * 2 } else { 0 })?);
            channel.plane(self.w as usize, self.h as usize, mode, &mut lengths)?
        };
        for (x, y, p) in img.enumerate_pixels_mut() {
            let (u, v) = (i64::from(x) - self.x, i64::from(y) - self.y);
            let mut value =
                if (0..i64::from(self.w)).contains(&u) && (0..i64::from(self.h)).contains(&v) {
                    data[v as usize * self.w as usize + u as usize]
                } else {
                    self.default
                };
            if self.flags & 4 != 0 {
                value = 255 - value;
            }
            p[3] = ((u16::from(p[3]) * u16::from(value) + 127) / 255) as u8;
        }
        Ok(())
    }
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
    let mut blend = r.take(4)?.try_into()?;
    let alpha = r.byte()? as f32 / 255.;
    let clipped = r.byte()? != 0;
    let mut smart = false;
    let visible = r.byte()? & 2 == 0;
    r.byte()?;
    let mut extra = r.block()?;
    let mut m = extra.block()?;
    let mask = if m.0.is_empty() {
        None
    } else {
        let top = i64::from(m.int()? as i32);
        let left = i64::from(m.int()? as i32);
        let mh = u32::try_from(i64::from(m.int()? as i32) - top)?;
        let mw = u32::try_from(i64::from(m.int()? as i32) - left)?;
        let default = m.byte()?;
        let flags = m.byte()?;
        let relative = flags & 1 != 0;
        Some(Mask {
            x: left - if relative { 0 } else { i64::from(x) },
            y: top - if relative { 0 } else { i64::from(y) },
            w: mw,
            h: mh,
            default,
            flags,
        })
    };
    extra.block()?;
    let len = extra.byte()? as usize;
    let bytes = extra.take(len)?;
    let mut name = std::str::from_utf8(bytes)
        .map(str::to_owned)
        .unwrap_or_else(|_| encoding_rs::GBK.decode(bytes).0.into_owned());
    extra.take((3 - len % 4) % 4)?;
    let mut group = 0;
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
            group = data.int()?;
            // Photoshop stores the folder's actual blend key in the section divider.
            if data.0.len() >= 8 && data.take(4)? == b"8BIM" {
                blend = data.take(4)?.try_into()?;
            }
        }
        smart |= matches!(key, b"SoLd" | b"SoLE" | b"PlLd" | b"plLd");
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
        clipped,
        smart,
        alpha,
        visible,
        group,
        mask,
    })
}
fn blend_mode(
    key: &[u8; 4],
    clipped: bool,
    degraded: &mut std::collections::BTreeSet<String>,
) -> &'static str {
    // Clipping chains still bake their base alpha. Blending against the
    // whole group instead of just the base would change their appearance.
    if !clipped {
        match key {
            b"scrn" => return "screen",
            b"over" => return "overlay",
            b"hLit" => return "hardLight",
            b"sLit" => return "softLight",
            b"dark" => return "darken",
            b"lite" => return "lighten",
            b"diff" => return "difference",
            b"smud" => return "exclusion",
            b"lddg" => return "linearDodge",
            b"lbrn" => return "linearBurn",
            b"div " => return "colorDodge",
            b"idiv" => return "colorBurn",
            _ => {}
        }
    }
    let label = match key {
        b"norm" => return "normal",
        b"mul " => return "multiply",
        b"pass" => "穿透",
        b"scrn" => "滤色",
        b"over" => "叠加",
        b"sLit" => "柔光",
        b"hLit" => "强光",
        b"dark" => "变暗",
        b"lite" => "变亮",
        b"div " => "颜色减淡",
        b"idiv" => "颜色加深",
        b"lddg" => "线性减淡",
        b"lbrn" => "线性加深",
        b"diff" => "差值",
        b"smud" => "排除",
        b"hue " => "色相",
        b"sat " => "饱和度",
        b"colr" => "颜色",
        b"lum " => "明度",
        _ => "未支持模式",
    };
    degraded.insert(format!(
        "{label}（{}）",
        String::from_utf8_lossy(key).escape_default()
    ));
    "normal"
}

// Keep only one base alpha plane, shared by all consecutive clipped siblings.
struct ClipBase {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    alpha: Vec<u8>,
    visible: bool,
    opacity: f32,
}
impl ClipBase {
    fn apply(&self, img: &mut RgbaImage, x: i32, y: i32) {
        let dx = i64::from(x) - i64::from(self.x);
        let dy = i64::from(y) - i64::from(self.y);
        for (u, v, p) in img.enumerate_pixels_mut() {
            let (u, v) = (i64::from(u) + dx, i64::from(v) + dy);
            p[3] = if (0..i64::from(self.w)).contains(&u) && (0..i64::from(self.h)).contains(&v) {
                let a = self.alpha[v as usize * self.w as usize + u as usize];
                ((u16::from(p[3]) * u16::from(a) + 127) / 255) as u8
            } else {
                0
            };
        }
    }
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
        let note_start = self.notices.len();
        let (mut empty, mut no_rgb, mut masks) = (0usize, 0usize, 0usize);
        let mut group_masks = 0;
        let mut degraded = std::collections::BTreeSet::new();
        let (mut previews, mut missing, mut baked, mut orphan, mut clipped_groups) =
            (0usize, 0usize, 0usize, 0usize, 0usize);
        if !section.0.is_empty() {
            let mut info = section.block()?;
            if !info.0.is_empty() {
                let count = (info.short()? as i16).unsigned_abs();
                ensure!(count <= 1024, "图层数超过 1024");
                let layers = (0..count)
                    .map(|_| record(&mut info))
                    .collect::<Result<Vec<_>>>()?;
                // PSD records are bottom-up: bounding divider precedes children and folder metadata.
                let mut stack = Vec::new();
                let mut folders = HashMap::new();
                for (index, layer) in layers.iter().enumerate() {
                    match layer.group {
                        3 => {
                            ensure!(stack.len() < 32, "PSD 分组过深");
                            stack.push(index);
                        }
                        1 | 2 => {
                            if let Some(open) = stack.pop() {
                                folders.insert(
                                    open,
                                    Folder {
                                        index,
                                        name: layer.name.chars().take(512).collect(),
                                        alpha: layer.alpha,
                                        visible: layer.visible,
                                        blend: blend_mode(
                                            &layer.blend,
                                            layer.clipped,
                                            &mut degraded,
                                        )
                                        .into(),
                                    },
                                );
                            }
                        }
                        _ => {}
                    }
                }
                let mut path = Vec::new();
                let mut base: Option<ClipBase> = None;
                let mut layers = layers.into_iter().enumerate().peekable();
                while let Some((index, mut layer)) = layers.next() {
                    if !layer.clipped || layer.group != 0 {
                        base = None;
                    }
                    if layer.clipped && matches!(layer.group, 1 | 2) {
                        clipped_groups += 1;
                    }
                    if let Some(folder) = folders.remove(&index) {
                        path.push(folder);
                    }
                    if matches!(layer.group, 1 | 2) {
                        // Folder metadata follows its children. Store a separate alpha
                        // asset in that folder so overlapping children are masked once.
                        let mut plane = None;
                        for (id, len) in &layer.channels {
                            let raw = info.take(*len)?;
                            if *id == -2 {
                                plane = Some(Reader(raw));
                            }
                        }
                        if let Some(mask) = layer.mask.filter(|m| m.flags & 2 == 0)
                            && path.last().is_some_and(|folder| folder.index == index)
                            && self.items[start..].iter().any(|item| {
                                item.layer
                                    .as_ref()
                                    .is_some_and(|l| l.folders.iter().any(|f| f.index == index))
                            })
                        {
                            if plane.is_none() && mask.w != 0 && mask.h != 0 {
                                self.notices.push(format!(
                                    "PSD：组「{}」缺少用户蒙版通道，未应用组蒙版。",
                                    layer.name
                                ));
                            } else {
                                ensure!(
                                    self.pixels + size(w, h)? <= 256 * MB,
                                    "PSD 组蒙版超过批次像素上限"
                                );
                                let mut canvas = RgbaImage::from_pixel(w, h, image::Rgba([255; 4]));
                                let mut mask = mask;
                                // record() normalizes coordinates to layer space.
                                mask.x += i64::from(layer.x);
                                mask.y += i64::from(layer.y);
                                mask.apply(&mut canvas, &mut plane.unwrap_or(Reader(&[])))?;
                                let pic = self.png(canvas)?;
                                self.still(format!("{} · 组蒙版", layer.name), pic, "PSD 组蒙版")?;
                                self.items.last_mut().unwrap().layer = Some(Layer {
                                    folders: path.clone(),
                                    document: start,
                                    title: name.clone(),
                                    center: [0.; 2],
                                    alpha: 1.,
                                    visible: true,
                                    blend: "psdGroupMask".into(),
                                });
                                group_masks += 1;
                            }
                        }
                        path.pop();
                        continue;
                    }
                    let usable = layer.group == 0
                        && layer.w != 0
                        && layer.h != 0
                        && [0, 1, 2]
                            .iter()
                            .all(|id| layer.channels.iter().any(|(c, _)| c == id));
                    if !usable {
                        if layer.smart && layer.group == 0 {
                            missing += 1;
                        } else if layer.group == 0 {
                            if layer.w == 0 || layer.h == 0 {
                                empty += 1;
                            } else {
                                no_rgb += 1;
                            }
                        }
                        for (_, len) in layer.channels {
                            info.take(len)?;
                        }
                        continue;
                    }
                    size(layer.w, layer.h)?;
                    let mut img = RgbaImage::from_pixel(layer.w, layer.h, image::Rgba([255; 4]));
                    let mut mask_data = None;
                    for (id, len) in layer.channels {
                        let mut c = Reader(info.take(len)?);
                        if id == -2 {
                            mask_data = Some(c);
                            continue;
                        }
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
                    if let (Some(mask), Some(mut data)) = (layer.mask, mask_data) {
                        mask.apply(&mut img, &mut data)?;
                        masks += 1;
                    }
                    if layer.clipped {
                        if let Some(base) = &base {
                            base.apply(&mut img, layer.x, layer.y);
                            layer.visible &= base.visible;
                            layer.alpha *= base.opacity;
                            baked += 1;
                        } else {
                            // Don't expose the entire unclipped artwork on stage.
                            layer.visible = false;
                            orphan += 1;
                        }
                    } else if layers
                        .peek()
                        .is_some_and(|(_, next)| next.group == 0 && next.clipped)
                    {
                        base = Some(ClipBase {
                            x: layer.x,
                            y: layer.y,
                            w: layer.w,
                            h: layer.h,
                            alpha: img.pixels().map(|p| p[3]).collect(),
                            visible: layer.visible,
                            opacity: layer.alpha,
                        });
                    }
                    let pic = self.png(img)?;
                    let origin = if layer.smart {
                        previews += 1;
                        "PSD 智能对象预览"
                    } else {
                        "PSD 图层"
                    };
                    self.still(layer.name, pic, origin)?;
                    self.items.last_mut().unwrap().layer = Some(Layer {
                        folders: path.clone(),
                        document: start,
                        title: name.clone(),
                        center: [
                            layer.x as f32 + (layer.w as f32 - w as f32) / 2.,
                            layer.y as f32 + (layer.h as f32 - h as f32) / 2.,
                        ],
                        alpha: layer.alpha,
                        blend: blend_mode(&layer.blend, layer.clipped, &mut degraded).into(),
                        visible: layer.visible,
                    });
                }
            }
        }
        self.notices.insert(
            note_start,
            format!(
                "PSD · {name} · {w} × {h} · 可用图层 {} · 烘入像素蒙版 {masks} 个",
                self.items.len() - start - group_masks
            ),
        );
        if group_masks > 0 {
            self.notices.push(format!("PSD：已导入 {group_masks} 个组蒙版，按文档画布裁切。请与组内图层一起放置；隐藏蒙版层可关闭蒙版。"));
        }
        if empty + no_rgb > 0 {
            self.notices.push(format!("PSD：跳过空尺寸图层 {empty} 个、缺少完整 RGB 通道的图层 {no_rgb} 个（不含智能对象）。"));
        }
        if !degraded.is_empty() {
            self.notices.push(format!(
                "PSD：未支持的混合模式或剪贴链混合 {}，已降级为正常混合。",
                degraded.into_iter().collect::<Vec<_>>().join("、")
            ));
        }
        if previews > 0 {
            self.notices.push(format!(
                "PSD：{previews} 个智能对象使用内置像素预览，不保留可编辑源或外部链接。"
            ));
        }
        if missing > 0 {
            self.notices.push(format!(
                "PSD：{missing} 个智能对象缺少可用 RGB 预览，已跳过独立图层。"
            ));
        }
        if baked > 0 {
            self.notices.push(format!("PSD：{baked} 个剪贴层已按基底透明度静态烘入，半透明边缘及混合效果可能有差异，移动后不会重新剪贴。"));
        }
        if orphan > 0 {
            self.notices.push(format!(
                "PSD：{orphan} 个剪贴层缺少同组像素基底，已保留原图并默认隐藏。"
            ));
        }
        if clipped_groups > 0 {
            self.notices.push(format!(
                "PSD：{clipped_groups} 个剪贴组不支持组级剪贴，已按普通分组导入。"
            ));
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
            self.notices
                .push("PSD：没有可用的独立像素层，改用合成图，不能分层编辑。".into());
        } else {
            self.notices.push("PSD 保留分组、像素层、位置、透明度、可见性和支持的混合模式。像素层用户蒙版烘入透明度；矢量蒙版、蒙版密度、羽化及图层样式未还原。".into());
        }
        Ok(())
    }
}
