//! PSD v1 RGB/8 planar channels.
use super::*;
#[cfg(test)]
mod tests;
mod vector_mask;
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
    vector: Option<vector_mask::VectorMask>,
    vector_density: u8,
    vector_feather: f32,
    alpha: f32,
    visible: bool,
    group: u32,
    mask: Option<Mask>,
}
#[derive(Clone)]
struct Mask {
    x: i64,
    y: i64,
    w: u32,
    h: u32,
    default: u8,
    flags: u8,
    density: u8,
    feather: f32,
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
            let (w, h) = (self.w as usize, self.h as usize);
            if matches!(mode, 2 | 3) {
                zip_plane(channel.0, w, h, mode)?
            } else {
                let mut lengths = Reader(channel.take(if mode == 1 { h * 2 } else { 0 })?);
                channel.plane(w, h, mode, &mut lengths)?
            }
        };
        let at = |x: i64, y: i64| {
            let (u, v) = (x - self.x, y - self.y);
            if (0..i64::from(self.w)).contains(&u) && (0..i64::from(self.h)).contains(&v) {
                data[v as usize * self.w as usize + u as usize]
            } else {
                self.default
            }
        };
        // Sample beyond the artwork bounds: a cropped mask need not end at the layer edge.
        let pad = (self.feather * 3.).ceil() as u32;
        let blurred = if pad > 0 {
            let (w, h) = (img.width() + 2 * pad, img.height() + 2 * pad);
            ensure!(
                u64::from(w) * u64::from(h) <= 48 * 1024 * 1024,
                "羽化画布超限"
            );
            let plane = image::GrayImage::from_fn(w, h, |x, y| {
                image::Luma([at(x as i64 - pad as i64, y as i64 - pad as i64)])
            });
            Some(image::imageops::fast_blur(&plane, self.feather))
        } else {
            None
        };
        for (x, y, p) in img.enumerate_pixels_mut() {
            let mut value = blurred.as_ref().map_or_else(
                || at(x.into(), y.into()),
                |plane| plane[(x + pad, y + pad)][0],
            );
            if self.flags & 4 != 0 {
                value = 255 - value;
            }
            value = 255 - (((255 - value) as u16 * self.density as u16 + 127) / 255) as u8;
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
    let mut vector_density = 255;
    let mut vector_feather = 0.;
    let mask = if m.0.is_empty() {
        None
    } else {
        let top = i64::from(m.int()? as i32);
        let left = i64::from(m.int()? as i32);
        let mh = u32::try_from(i64::from(m.int()? as i32) - top)?;
        let mw = u32::try_from(i64::from(m.int()? as i32) - left)?;
        let default = m.byte()?;
        let flags = m.byte()?;
        let params = if flags & 16 != 0 { m.byte()? } else { 0 };
        let density = if params & 1 != 0 { m.byte()? } else { 255 };
        let feather = if params & 2 != 0 {
            let f = f64::from_be_bytes(m.take(8)?.try_into()?);
            ensure!(f.is_finite() && f >= 0., "蒙版羽化半径无效");
            f.min(128.) as f32
        } else {
            0.
        };
        if params & 4 != 0 {
            vector_density = m.byte()?;
        }
        if params & 8 != 0 {
            let f = f64::from_be_bytes(m.take(8)?.try_into()?);
            ensure!(f.is_finite() && f >= 0., "矢量蒙版羽化半径无效");
            vector_feather = f.min(128.) as f32;
        }
        let relative = flags & 1 != 0;
        Some(Mask {
            x: left - if relative { 0 } else { i64::from(x) },
            y: top - if relative { 0 } else { i64::from(y) },
            w: mw,
            h: mh,
            default,
            density,
            feather,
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
    let mut vector = None;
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
        if matches!(key, b"vmsk" | b"vsms") {
            vector = Some(vector_mask::VectorMask::parse(data).unwrap_or_default());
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
        clipped,
        smart,
        vector,
        vector_density,
        vector_feather,
        alpha,
        visible,
        group,
        mask,
    })
}

impl Record {
    fn vector_active(&self) -> bool {
        self.vector.as_ref().is_some_and(|v| v.active())
    }

    fn apply_masks(
        &self,
        img: &mut RgbaImage,
        mut pixels: Option<Reader<'_>>,
        (x, y): (i32, i32),
        document: (u32, u32),
        notes: &mut std::collections::BTreeSet<String>,
    ) -> Result<bool> {
        let mut applied = false;
        if let Some(mask) = self.mask.as_ref().filter(|m| m.flags & 2 == 0) {
            if pixels.is_some() || mask.w == 0 || mask.h == 0 {
                let mut mask = mask.clone();
                mask.x += i64::from(self.x) - i64::from(x);
                mask.y += i64::from(self.y) - i64::from(y);
                mask.apply(img, &mut pixels.take().unwrap_or(Reader(&[])))?;
                applied = true;
            } else {
                notes.insert("PSD：部分图层缺少用户蒙版像素，已跳过该像素蒙版。".into());
            }
        }
        if let Some(vector) = &self.vector {
            if applied && self.channels.iter().any(|(id, _)| *id == -3) {
                // The presence of a real user mask identifies -2 as the combined preview.
                notes.insert(
                    "PSD：同时含 -2 与 -3 蒙版的图层使用合并像素蒙版，避免重复应用矢量路径。"
                        .into(),
                );
            } else if vector.active() {
                vector.apply(
                    img,
                    (x, y),
                    document,
                    self.vector_density,
                    self.vector_feather,
                )?;
                notes.insert("PSD：矢量路径按文档坐标栅格化并烘入透明度，羽化为高斯近似，半径上限 128 像素。".into());
                applied = true;
            } else if !vector.supported() {
                notes.insert("PSD：部分矢量蒙版含开放路径或不支持的数据，已跳过这些蒙版。".into());
            }
        }
        Ok(applied)
    }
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

// Each folder owns its sibling chain. Only collect coverage for group bases
// (and their descendants); clipped siblings never enlarge the silhouette.
struct Scope {
    outer: Option<ClipBase>,
    coverage: Option<ClipBase>,
}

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
    fn merge(&mut self, x: i32, y: i32, w: u32, alpha: impl Iterator<Item = u8>, opacity: f32) {
        for (i, a) in alpha.enumerate() {
            let u = x as i64 + (i % w as usize) as i64;
            let v = y as i64 + (i / w as usize) as i64;
            if (0..self.w as i64).contains(&u) && (0..self.h as i64).contains(&v) {
                let dst = &mut self.alpha[v as usize * self.w as usize + u as usize];
                *dst += ((255 - *dst) as f32 * a as f32 * opacity / 255.).round() as u8;
            }
        }
    }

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
        let (mut empty, mut no_rgb, mut masks, mut pixel_masks) = (0usize, 0usize, 0usize, 0usize);
        let mut group_masks = 0;
        let mut mask_notes = std::collections::BTreeSet::new();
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
                if layers
                    .iter()
                    .any(|l| l.mask.as_ref().is_some_and(|m| m.feather > 0.))
                {
                    self.notices
                        .push("PSD：用户蒙版羽化按高斯近似烘入，半径上限 128 像素。".into());
                }
                let mut stack = Vec::new();
                let mut folders = HashMap::new();
                let (mut isolated_pass, mut faded_pass) = (false, false);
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
                                        blend: if &layer.blend == b"pass" {
                                            if layer.clipped
                                                || layer.vector_active()
                                                || layer
                                                    .mask
                                                    .as_ref()
                                                    .is_some_and(|m| m.flags & 2 == 0)
                                            {
                                                isolated_pass = true;
                                                "normal"
                                            } else {
                                                faded_pass |= layer.alpha < 1.;
                                                "passThrough"
                                            }
                                        } else {
                                            blend_mode(&layer.blend, layer.clipped, &mut degraded)
                                        }
                                        .into(),
                                    },
                                );
                            }
                        }
                        _ => {}
                    }
                }
                if isolated_pass {
                    self.notices
                        .push("PSD：带蒙版或剪贴的穿透组按隔离组近似导入。".into());
                }
                if faded_pass {
                    self.notices
                        .push("PSD：半透明穿透组的不透明度按子层分配。".into());
                }
                let mut path = Vec::new();
                let mut base: Option<ClipBase> = None;
                let clipped: Vec<_> = layers
                    .iter()
                    .enumerate()
                    .map(|(i, l)| {
                        folders
                            .get(&i)
                            .map_or(l.group == 0 && l.clipped, |f| layers[f.index].clipped)
                    })
                    .collect();
                let mut scopes: Vec<Scope> = vec![];
                let mut coverage_work = 0usize;
                for (index, mut layer) in layers.into_iter().enumerate() {
                    let needs_base = clipped.get(index + 1) == Some(&true);
                    if layer.group == 0 && !layer.clipped {
                        base = None;
                    }
                    if let Some(mut folder) = folders.remove(&index) {
                        let outer = if clipped[index] {
                            if let Some(b) = &base {
                                folder.visible &= b.visible;
                                folder.alpha *= b.opacity;
                                clipped_groups += 1;
                            } else {
                                folder.visible = false;
                                orphan += 1;
                            }
                            base.take()
                        } else {
                            base = None;
                            None
                        };
                        let collect = !clipped[index]
                            && (clipped.get(folder.index + 1) == Some(&true)
                                || scopes.last().is_some_and(|s| s.coverage.is_some()));
                        let coverage = if collect {
                            let area = size(w, h)?;
                            coverage_work += area;
                            ensure!(coverage_work <= 128 * MB, "PSD 组剪贴画布超限");
                            Some(ClipBase {
                                x: 0,
                                y: 0,
                                w,
                                h,
                                visible: folder.visible,
                                opacity: folder.alpha,
                                alpha: vec![0; area],
                            })
                        } else {
                            None
                        };
                        scopes.push(Scope { outer, coverage });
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
                        let Some(Scope {
                            outer,
                            mut coverage,
                        }) = scopes.pop()
                        else {
                            base = None;
                            continue;
                        };
                        if (layer.mask.as_ref().is_some_and(|m| m.flags & 2 == 0)
                            || layer.vector.is_some()
                            || outer.is_some())
                            && self.items[start..].iter().any(|item| {
                                item.layer
                                    .as_ref()
                                    .is_some_and(|l| l.folders.iter().any(|f| f.index == index))
                            })
                        {
                            ensure!(
                                self.pixels + size(w, h)? <= 256 * MB,
                                "PSD 组蒙版超过批次像素上限"
                            );
                            let mut canvas = RgbaImage::from_pixel(w, h, image::Rgba([255; 4]));
                            let applied = layer.apply_masks(
                                &mut canvas,
                                plane,
                                (0, 0),
                                (w, h),
                                &mut mask_notes,
                            )?;
                            if let Some(b) = &outer {
                                b.apply(&mut canvas, 0, 0);
                            }
                            if let Some(c) = &mut coverage {
                                for (a, p) in c.alpha.iter_mut().zip(canvas.pixels()) {
                                    *a = ((*a as u16 * p[3] as u16 + 127) / 255) as u8;
                                }
                            }
                            if applied || outer.is_some() {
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
                        if let Some(c) = coverage.as_ref().filter(|c| c.visible)
                            && let Some(parent) =
                                scopes.last_mut().and_then(|s| s.coverage.as_mut())
                        {
                            parent.merge(0, 0, w, c.alpha.iter().copied(), c.opacity);
                        }
                        base = if layer.clipped {
                            outer
                        } else if needs_base {
                            coverage
                        } else {
                            None
                        };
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
                    for &(id, len) in &layer.channels {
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
                        let data = match mode {
                            2 | 3 => zip_plane(c.0, layer.w as usize, layer.h as usize, mode)?,
                            _ => c.plane(layer.w as usize, layer.h as usize, mode, &mut lengths)?,
                        };
                        let channel = if id < 0 { 3 } else { id as usize };
                        for (p, x) in img.pixels_mut().zip(data) {
                            p[channel] = x;
                        }
                    }
                    let has_pixel_mask = layer.mask.as_ref().is_some_and(|m| {
                        m.flags & 2 == 0 && (mask_data.is_some() || m.w == 0 || m.h == 0)
                    });
                    if layer.apply_masks(
                        &mut img,
                        mask_data,
                        (layer.x, layer.y),
                        (w, h),
                        &mut mask_notes,
                    )? {
                        masks += 1;
                        pixel_masks += usize::from(has_pixel_mask);
                    }
                    if !layer.clipped
                        && layer.visible
                        && let Some(c) = scopes.last_mut().and_then(|s| s.coverage.as_mut())
                    {
                        c.merge(
                            layer.x,
                            layer.y,
                            layer.w,
                            img.pixels().map(|p| p[3]),
                            layer.alpha,
                        );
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
                    } else if needs_base {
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
                "PSD · {name} · {w} × {h} · 可用图层 {} · 烘入像素蒙版 {pixel_masks} 个 · 蒙版烘入图层 {masks} 个",
                self.items.len() - start - group_masks
            ),
        );
        self.notices.extend(mask_notes);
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
                "PSD：{orphan} 个剪贴层缺少同组剪贴基底，已保留原图并默认隐藏。"
            ));
        }
        if clipped_groups > 0 {
            self.notices.push(format!(
                "PSD：{clipped_groups} 个剪贴组已按同级基底静态生成组蒙版，移动后不会重新剪贴。"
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
            self.notices.push("PSD 保留分组、像素层、位置、透明度、可见性和支持的混合模式。用户像素蒙版按密度和羽化近似烘入透明度。图层样式仅取决于文件中保存的像素。".into());
        }
        Ok(())
    }
}

fn zip_plane(bytes: &[u8], w: usize, h: usize, mode: u16) -> Result<Vec<u8>> {
    let mut pixels = inflate(bytes, w * h)?;
    if mode == 3 {
        for row in pixels.chunks_exact_mut(w) {
            for x in 1..w {
                row[x] = row[x].wrapping_add(row[x - 1]);
            }
        }
    }
    Ok(pixels)
}
