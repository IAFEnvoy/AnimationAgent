use super::*;
use tiny_skia as sk;

#[derive(Default)]
pub(super) struct VectorMask {
    flags: Option<u32>,
    initial: u8,
    paths: Vec<(u16, sk::Path)>,
}

impl VectorMask {
    pub(super) fn parse(mut data: Reader<'_>) -> Result<Self> {
        ensure!(data.int()? == 3, "PSD 矢量蒙版版本无效");
        let mut mask = Self {
            flags: Some(data.int()?),
            ..Self::default()
        };
        while !data.0.is_empty() {
            let selector = data.short()?;
            let mut record = Reader(data.take(24)?);
            match selector {
                0 => {
                    let count = record.short()?;
                    let op = record.short()?;
                    ensure!(
                        count >= 2 && op <= 3 && mask.paths.len() < 256,
                        "不支持的 PSD 子路径"
                    );
                    let knots = (0..count)
                        .map(|_| {
                            ensure!(matches!(data.short()?, 1 | 2), "PSD 路径节点无效");
                            let mut point = || -> Result<sk::Point> {
                                let y = data.int()? as i32 as f32 / 16777216.;
                                let x = data.int()? as i32 as f32 / 16777216.;
                                Ok(sk::Point::from_xy(x, y))
                            };
                            Ok([point()?, point()?, point()?])
                        })
                        .collect::<Result<Vec<_>>>()?;
                    let mut path = sk::PathBuilder::new();
                    path.move_to(knots[0][1].x, knots[0][1].y);
                    for i in 0..knots.len() {
                        let [c, p, _] = knots[(i + 1) % knots.len()];
                        let a = knots[i][2];
                        path.cubic_to(a.x, a.y, c.x, c.y, p.x, p.y);
                    }
                    path.close();
                    if let Some(path) = path.finish() {
                        mask.paths.push((op, path));
                    }
                }
                6 | 7 => {}
                8 => mask.initial = if record.short()? == 0 { 0 } else { 255 },
                _ => bail!("不支持的 PSD 路径记录"),
            }
        }
        Ok(mask)
    }

    pub(super) fn supported(&self) -> bool {
        self.flags.is_some()
    }

    pub(super) fn active(&self) -> bool {
        self.flags.is_some_and(|flags| flags & 4 == 0)
    }

    pub(super) fn apply(
        &self,
        image: &mut RgbaImage,
        (x, y): (i32, i32),
        (document_w, document_h): (u32, u32),
        density: u8,
        feather: f32,
    ) -> Result<()> {
        let pad = (feather * 3.).ceil() as u32;
        let (w, h) = (image.width() + 2 * pad, image.height() + 2 * pad);
        let area = u64::from(w) * u64::from(h);
        ensure!(
            area * self.paths.len().max(1) as u64 <= 128 * MB as u64,
            "PSD 矢量蒙版画布超限"
        );
        let transform = sk::Transform::from_row(
            document_w as f32,
            0.,
            0.,
            document_h as f32,
            pad as f32 - x as f32,
            pad as f32 - y as f32,
        );
        let mul = |a: u8, b: u8| ((u16::from(a) * u16::from(b) + 127) / 255) as u8;
        let mut coverage = vec![self.initial; area as usize];
        let mut stencil = sk::Mask::new(w, h).context("PSD 矢量蒙版尺寸无效")?;
        for (op, path) in &self.paths {
            stencil.data_mut().fill(0);
            stencil.fill_path(path, sk::FillRule::EvenOdd, true, transform);
            for (a, &b) in coverage.iter_mut().zip(stencil.data()) {
                *a = match op {
                    0 => mul(*a, 255 - b).saturating_add(mul(255 - *a, b)),
                    1 => *a + mul(255 - *a, b),
                    2 => mul(*a, 255 - b),
                    _ => mul(*a, b),
                };
            }
        }
        let mut coverage =
            image::GrayImage::from_raw(w, h, coverage).context("PSD 矢量蒙版尺寸无效")?;
        if pad > 0 {
            coverage = image::imageops::fast_blur(&coverage, feather);
        }
        let invert = self.flags.is_some_and(|flags| flags & 1 != 0);
        for (x, y, p) in image.enumerate_pixels_mut() {
            let value = coverage[(x + pad, y + pad)][0];
            p[3] = mul(
                p[3],
                255 - mul(if invert { value } else { 255 - value }, density),
            );
        }
        Ok(())
    }
}
