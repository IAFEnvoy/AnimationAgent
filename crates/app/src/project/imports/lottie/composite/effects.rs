use super::*;
use std::collections::BTreeSet;

enum Kind {
    Fill,
    Tint,
    Blur,
    Shadow,
}
pub(super) struct Effect {
    kind: Kind,
    params: Vec<Option<AnimatedValue>>,
}

pub(super) fn parse(raw: &[V], notes: &mut BTreeSet<String>) -> Result<Vec<Effect>> {
    let mut out = vec![];
    for e in raw {
        if e["en"] == 0 || e["en"] == false {
            continue;
        }
        let kind = match (e["mn"].as_str(), e["ty"].as_u64()) {
            (Some("ADBE Fill"), _) | (_, Some(21)) => Kind::Fill,
            (Some("ADBE Tint"), _) | (_, Some(20)) => Kind::Tint,
            (Some("ADBE Gaussian Blur 2" | "ADBE Gaussian Blur"), _) | (_, Some(29)) => Kind::Blur,
            (Some("ADBE Drop Shadow"), _) | (_, Some(25)) => Kind::Shadow,
            _ => {
                if notes.len() < 12 {
                    let label = e["mn"].as_str().or(e["nm"].as_str()).unwrap_or("未知");
                    notes.insert(format!(
                        "Lottie：已跳过不支持的图片特效「{}」(ty={:?})。",
                        label.chars().take(64).collect::<String>(),
                        e["ty"].as_u64().unwrap_or_default()
                    ));
                }
                continue;
            }
        };
        let fields = e["ef"].as_array().map(Vec::as_slice).unwrap_or_default();
        ensure!(
            fields.len() <= 64 && out.len() < 16,
            "图片特效参数或数量超限"
        );
        let mut params = vec![];
        for i in 0..7 {
            let named = match (&kind, i) {
                (Kind::Fill, 2) => Some("ADBE Fill-0002"),
                (Kind::Fill, 6) => Some("ADBE Fill-0005"),
                _ => None,
            };
            let field = named
                .and_then(|mn| fields.iter().find(|f| f["mn"] == mn))
                .or_else(|| fields.get(i));
            params.push(
                field
                    .and_then(|f| f.get("v"))
                    .filter(|v| v.get("k").is_some())
                    .map(|v| serde_json::from_value(v.clone()))
                    .transpose()?,
            );
        }
        if params[if matches!(kind, Kind::Fill) { 2 } else { 0 }].is_none() {
            notes.insert("Lottie：图片特效缺少必要参数，已跳过。".into());
            continue;
        }
        notes.insert(
            "Lottie：图片及预合成特效按画布像素近似烘入；模糊方向、边缘重复和特效内部蒙版未还原。"
                .into(),
        );
        out.push(Effect { kind, params });
    }
    Ok(out)
}
impl Effect {
    pub(super) fn apply(&self, pm: &mut sk::Pixmap, t: f32) -> Result<()> {
        let val = |i: usize, axis, default| sample(self.params[i].as_ref(), axis, t, default);
        let color = |i, default| [0, 1, 2].map(|c| val(i, c, default).clamp(0., 1.));
        let (w, h) = (pm.width(), pm.height());
        match self.kind {
            Kind::Fill | Kind::Tint => {
                let fill = matches!(self.kind, Kind::Fill);
                let (black, white, mix) = if fill {
                    (color(2, 0.), color(2, 0.), val(6, 0, 1.))
                } else {
                    (color(0, 0.), color(1, 1.), val(2, 0, 100.) / 100.)
                };
                for p in pm.data_mut().chunks_exact_mut(4) {
                    let a = p[3] as f32;
                    let gray = 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32;
                    for c in 0..3 {
                        let mapped = black[c] * (a - gray) + white[c] * gray;
                        p[c] = if fill {
                            mapped * mix.clamp(0., 1.)
                        } else {
                            p[c] as f32 + (mapped - p[c] as f32) * mix.clamp(0., 1.)
                        }
                        .round() as u8;
                    }
                    if fill {
                        p[3] = (a * mix.clamp(0., 1.)).round() as u8;
                    }
                }
            }
            Kind::Blur => {
                let sigma = (val(0, 0, 0.) * 0.5).min(128.);
                if sigma > 0. {
                    let img =
                        RgbaImage::from_raw(w, h, pm.data().to_vec()).context("模糊尺寸错误")?;
                    pm.data_mut()
                        .copy_from_slice(image::imageops::fast_blur(&img, sigma).as_raw());
                }
            }
            Kind::Shadow => {
                let rgb = color(0, 0.);
                let opacity = (val(1, 0, 255.) / 255.).clamp(0., 1.);
                let angle = val(2, 0, 135.).to_radians();
                let distance = val(3, 0, 5.).clamp(-32768., 32768.);
                let dx = (angle.sin() * distance).round() as i64;
                let dy = (-angle.cos() * distance).round() as i64;
                let sigma = (val(4, 0, 0.) * 0.5).min(128.);
                let mut alpha = image::GrayImage::from_fn(w, h, |x, y| {
                    image::Luma([pm.data()[((y * w + x) * 4 + 3) as usize]])
                });
                if sigma > 0. {
                    alpha = image::imageops::fast_blur(&alpha, sigma);
                }
                for (i, p) in pm.data_mut().chunks_exact_mut(4).enumerate() {
                    let x = (i % w as usize) as i64 - dx;
                    let y = (i / w as usize) as i64 - dy;
                    if (0..w as i64).contains(&x) && (0..h as i64).contains(&y) {
                        let a = alpha[(x as u32, y as u32)][0] as f32
                            * opacity
                            * (1. - p[3] as f32 / 255.);
                        for c in 0..3 {
                            p[c] = (p[c] as f32 + rgb[c] * a).round() as u8;
                        }
                        p[3] = (p[3] as f32 + a).round() as u8;
                    }
                }
            }
        }
        Ok(())
    }
}
