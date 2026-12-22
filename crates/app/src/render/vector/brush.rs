use super::*;

// Sample at regular distances in path space. Noise depends on the sample number only,
// so scrubbing or exporting frames out of order cannot change a brush mark.
pub(super) fn textured(s: &V, pm: &mut sk::Pixmap, paint: &sk::Paint, tr: sk::Transform) -> bool {
    let kind = st(s, "brush");
    if !matches!(kind, "RaggedStroke" | "HatchedStroke" | "StippleStroke") {
        return false;
    }
    let data = &s["brushSource"];
    let weight = n(s, "weight", 1.).clamp(0.1, 1024.);
    let step = n(s, "spacing", 4.).clamp(0.5, 300.);
    let amplitude = n(s, "roughness", 0.6).clamp(0., 2.);
    let mut pb = sk::PathBuilder::new();
    let mut seed = 137u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as f32 / u32::MAX as f32 - 0.5
    };
    let mut count = 0;
    'outer: for path in arr(s, "paths") {
        let mut next = 0.;
        let mut first = true;
        for pair in arr(path, "points").windows(2) {
            let a = [n(&pair[0], "x", 0.), n(&pair[0], "y", 0.)];
            let b = [n(&pair[1], "x", 0.), n(&pair[1], "y", 0.)];
            let c = [n(&pair[1], "cx", b[0]), n(&pair[1], "cy", b[1])];
            // For n uniform subdivisions the maximum chord error is
            // |A - 2C + B| / (4 n²). Aim for a quarter of a raster pixel.
            let dx = (a[0] - 2. * c[0] + b[0]) * tr.sx;
            let dy = (a[1] - 2. * c[1] + b[1]) * tr.sy;
            let steps = dx.hypot(dy).sqrt().ceil().clamp(16., 256.) as usize;
            let mut prev = a;
            for j in 1..=steps {
                let t = j as f32 / steps as f32;
                let u = 1. - t;
                let p = [0, 1].map(|i| u * u * a[i] + 2. * u * t * c[i] + t * t * b[i]);
                let length = (p[0] - prev[0]).hypot(p[1] - prev[1]);
                if length < 0.00001 {
                    continue;
                }
                let dx = (p[0] - prev[0]) / length;
                let dy = (p[1] - prev[1]) / length;
                while next < length {
                    if count >= 32768 {
                        break 'outer;
                    }
                    let offset = noise() * weight * amplitude;
                    let x = prev[0] + dx * next - dy * offset;
                    let y = prev[1] + dy * next + dx * offset;
                    match kind {
                        "RaggedStroke" => {
                            if first {
                                pb.move_to(x, y)
                            } else {
                                pb.line_to(x, y)
                            }
                        }
                        "HatchedStroke" => {
                            let len = weight
                                * 0.5
                                * if data["length"] == "equal" {
                                    1.
                                } else {
                                    1. + noise() * 0.6
                                };
                            let angle = if data["rotate"] == "none" {
                                0.
                            } else {
                                noise() * amplitude
                            };
                            let (x1, y1) = ((dy + angle * dx) * len, (-dx + angle * dy) * len);
                            pb.move_to(x - x1, y - y1);
                            if data["curve"] == "straight" {
                                pb.line_to(x + x1, y + y1)
                            } else {
                                pb.quad_to(x + dx * len * 0.4, y + dy * len * 0.4, x + x1, y + y1)
                            }
                        }
                        _ => {
                            let r = if data["variation"] == "one size" {
                                1.
                            } else {
                                1. + noise()
                            };
                            pb.push_circle(x, y, (weight * 0.12 * r).max(0.35));
                        }
                    }
                    first = false;
                    count += 1;
                    next += step;
                }
                next -= length;
                prev = p;
            }
        }
    }
    if let Some(path) = pb.finish() {
        if kind == "StippleStroke" {
            pm.fill_path(&path, paint, sk::FillRule::Winding, tr, None)
        } else {
            let width = if kind == "RaggedStroke" {
                weight
            } else {
                (weight * 0.12).max(0.5)
            };
            pm.stroke_path(
                &path,
                paint,
                &sk::Stroke {
                    width,
                    line_join: sk::LineJoin::Round,
                    line_cap: sk::LineCap::Round,
                    ..Default::default()
                },
                tr,
                None,
            );
        }
    }
    true
}
