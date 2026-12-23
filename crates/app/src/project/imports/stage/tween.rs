use super::*;
use std::f32::consts::{PI, TAU};

fn pose(key: Key<'_>, center: [f32; 2], pivot: [f32; 2]) -> V {
    let el = key.el;
    // Keep the group editable, but place its children in timeline coordinates.
    let place = if el.has_tag_name("DOMGroup") {
        ID
    } else {
        key.matrix
    };
    let transform = place.mul(Aff(1., 0., center[0], 0., 1., center[1]));
    let mut v = json!({"transformOriginX":pivot[0],"transformOriginY":pivot[1]});
    transform.apply_to(&mut v);
    let a = child(el, "color")
        .and_then(|c| child(c, "Color"))
        .map_or(1., |c| {
            num(c, "alphaMultiplier", 1.) + num(c, "alphaOffset", 0.) / 255.
        });
    v["alpha"] = json!(a.clamp(0., 1.));
    v
}
fn track(kind: &str, ms: f32, keys: Vec<V>) -> V {
    json!({"id":uid(),"aaXfl":true,"trackType":kind,"targetObjectId":"_self","easing":"linear","duration":ms,"keyframes":keys})
}
fn pair(s: &str) -> Option<(f32, f32)> {
    let mut a = s
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|v| !v.is_empty())
        .map(|s| s.parse::<f32>().ok().filter(|x| x.is_finite()));
    Some((a.next()??, a.next()??))
}
struct Point {
    time: f32,
    y: f32,
    prev: (f32, f32),
    next: (f32, f32),
    hold: bool,
}
fn interpolate(points: &[Point], t: f32) -> f32 {
    let j = points.partition_point(|p| p.time <= t);
    if j == 0 {
        return points[0].y;
    }
    let a = &points[j - 1];
    if j == points.len() || a.hold {
        return a.y;
    }
    let b = &points[j];
    let cubic = |a: f32, b: f32, c: f32, d: f32, u: f32| {
        let v = 1. - u;
        a * v * v * v + 3. * b * v * v * u + 3. * c * v * u * u + d * u * u * u
    };
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..20 {
        let u = (lo + hi) / 2.;
        if cubic(a.time, a.next.0, b.prev.0, b.time, u) < t {
            lo = u
        } else {
            hi = u
        }
    }
    cubic(a.y, a.next.1, b.prev.1, b.y, (lo + hi) / 2.)
}
// Motion XML uses its own time base. Sample its property curves at source frame edges.
fn curves(frame: Node) -> Vec<(String, Vec<Point>)> {
    let mut curves = vec![];
    for prop in frame.descendants().filter(|n| n.has_tag_name("Property")) {
        let name = prop.attribute("id").unwrap_or_default();
        if !matches!(
            name,
            "Motion_X"
                | "Motion_Y"
                | "Rotation_Z"
                | "Scale_X"
                | "Scale_Y"
                | "Alpha_Amount"
                | "Alpha"
        ) {
            continue;
        }
        let mut points = vec![];
        for k in prop.children().filter(|n| n.has_tag_name("Keyframe")) {
            let Some((x, y)) = k.attribute("anchor").and_then(pair) else {
                continue;
            };
            let offset = num(k, "timevalue", 0.);
            let handle = |key| {
                let (u, v) = k.attribute(key).and_then(pair).unwrap_or((x, y));
                (offset + u, v)
            };
            points.push(Point {
                time: offset + x,
                y,
                prev: handle("previous"),
                next: handle("next"),
                hold: k.attribute("roving") == Some("hold"),
            });
        }
        points.sort_by(|a, b| a.time.total_cmp(&b.time));
        if !points.is_empty() {
            curves.push((name.into(), points));
        }
    }
    curves
}
impl Builder<'_> {
    pub(super) fn motion(
        &mut self,
        o: &mut V,
        keys: &[Key],
        total: u32,
        center: [f32; 2],
        clock: &[V],
    ) -> Result<()> {
        let first = keys[0];
        let end = keys.last().unwrap().end;
        let ms = total as f32 * 1000. / self.stage.fps;
        let origin = |el| {
            child(el, "transformationPoint")
                .and_then(|n| child(n, "Point"))
                .map_or([-center[0], -center[1]], |p| {
                    [num(p, "x", 0.) - center[0], num(p, "y", 0.) - center[1]]
                })
        };
        let grade = appearance::grade(first.el);
        let grade_changes = keys
            .iter()
            .skip(1)
            .any(|k| appearance::grade(k.el) != grade);
        let color = appearance::ColorMap::read(first.el);
        let tint = keys
            .iter()
            .skip(1)
            .any(|k| appearance::ColorMap::read(k.el) != color);
        let pivot = origin(first.el);
        let changing = keys.iter().any(|k| origin(k.el) != pivot);
        let base = pose(first, center, pivot);
        o.as_object_mut()
            .unwrap()
            .extend(base.as_object().unwrap().clone());
        let mut tracks = vec![];
        let mut points = vec![];
        let mut last_angle = None;
        for (i, key) in keys.iter().enumerate() {
            let pivot = origin(key.el);
            let mut v = pose(*key, center, pivot);
            if grade_changes {
                v["aaXflGrade"] = json!(appearance::grade(key.el));
            }
            if tint {
                v["aaXflColor"] = appearance::ColorMap::read(key.el).params();
            }
            if changing {
                v["aaXflPivot"] = json!(pivot);
            }
            // Aff::local uses the base mirror for pivot translation throughout a track.
            if v["flipX"] != o["flipX"] {
                let delta = if v["flipX"] == true { -2. } else { 2. };
                v["x"] = json!(n(&v, "x", 0.) + delta * pivot[0]);
            }
            let mut angle = n(&v, "rotation", 0.);
            if let Some(prev) = last_angle {
                let prev: f32 = prev;
                let from = keys[i - 1].frame;
                let mut delta = (angle - prev + PI).rem_euclid(TAU) - PI;
                if (delta + PI).abs() < 1e-5 && angle > prev {
                    delta = PI;
                }
                let turns = num(from, "motionTweenRotateTimes", 0.) * TAU;
                match from.attribute("motionTweenRotate") {
                    Some("clockwise") => delta = delta.rem_euclid(TAU) + turns,
                    Some("counter-clockwise") | Some("counterclockwise") => {
                        delta = -(-delta).rem_euclid(TAU) - turns
                    }
                    _ => {}
                }
                angle = prev + delta;
            }
            last_angle = Some(angle);
            v["rotation"] = json!(angle);
            let f = key.frame;
            let motion = if key.el.parent().is_some_and(|p| p.has_tag_name("elements")) {
                f.descendants().find(|c| c.has_tag_name("AnimationCore"))
            } else {
                None
            };
            if let Some(core) = motion {
                let props = curves(core);
                ensure!(props.len() <= 32, "运动属性数量超限");
                let duration = num(
                    core,
                    "duration",
                    num(core, "TimeScale", 1.) * (key.end - key.at) as f32 / self.stage.fps,
                );
                if !props.is_empty() {
                    self.spend((key.end - key.at) as usize)?;
                    for frame in key.at..key.end {
                        let time = (frame - key.at) as f32 * duration / (key.end - key.at) as f32;
                        let mut p = v.clone();
                        p["aaMotion"] = json!(true);
                        if o["aaVector"].is_object() {
                            p["aaPose"] = json!(i);
                        }
                        for (name, curve) in &props {
                            let value = interpolate(curve, time);
                            let (k, amount) = match name.as_str() {
                                "Motion_X" => ("x", n(&v, "x", 0.) + value),
                                "Motion_Y" => ("y", n(&v, "y", 0.) + value),
                                "Rotation_Z" => ("rotation", angle + value.to_radians()),
                                "Scale_X" => ("scaleX", n(&v, "scaleX", 1.) * value / 100.),
                                "Scale_Y" => ("scaleY", n(&v, "scaleY", 1.) * value / 100.),
                                _ => ("alpha", value / 100.),
                            };
                            p[k] = json!(amount);
                        }
                        p["time"] = json!(frame as f32 / total as f32);
                        if frame + 1 == key.end {
                            p["aaHold"] = json!(true);
                        }
                        points.push(p);
                    }
                    self.warn("运动补间已按源帧采样为可编辑姿态");
                    continue;
                }
                self.warn("无法识别的运动曲线保留起始姿态");
            }
            v["time"] = json!(key.at as f32 / total as f32);
            if o["aaVector"].is_object() {
                v["aaPose"] = json!(i);
            }
            if !matches!(f.attribute("tweenType"), Some("motion" | "shape")) {
                v["aaHold"] = json!(true);
            } else {
                if f.attribute("tweenType") == Some("motion")
                    && i + 1 < keys.len()
                    && let Some(mut paths) = shape::guide(
                        key,
                        key.matrix.xy(center[0] + pivot[0], center[1] + pivot[1]),
                        keys[i + 1].matrix.xy(
                            center[0] + origin(keys[i + 1].el)[0],
                            center[1] + origin(keys[i + 1].el)[1],
                        ),
                    )
                {
                    self.spend(paths.iter().map(|p| arr(p, "points").len()).sum())?;
                    v["aaGuide"] = paths.remove(0);
                    if !paths.is_empty() {
                        v["aaBranches"] = V::Array(paths);
                    }
                    v["aaOrient"] = json!(f.attribute("motionTweenOrientToPath") == Some("true"));
                }
                let ease = f
                    .descendants()
                    .find(|e| e.has_tag_name("MorphShape"))
                    .map_or(0., |m| num(m, "acceleration", 0.));
                v["aaEase"] = json!(num(f, "acceleration", ease).clamp(-100., 100.));
                if let Some(e) = f.descendants().find(|n| n.has_tag_name("CustomEase")) {
                    let pts = e
                        .children()
                        .filter(|n| n.has_tag_name("Point"))
                        .map(|p| json!([num(p, "x", 0.), num(p, "y", 0.)]))
                        .collect::<Vec<_>>();
                    if pts.len() == 4 {
                        v["aaCurve"] = json!(pts);
                    }
                }
            }
            points.push(v);
        }
        if points.len() > 1 || points.first().is_some_and(|p| p["aaMotion"] == true) {
            for field in ["scaleX", "scaleY", "alpha"] {
                if n(o, field, 1.).abs() < 1e-7 {
                    o[field] = json!(1.);
                }
            }
            for p in &mut points {
                for field in ["x", "y", "rotation", "aaShearX"] {
                    p[field] = json!(n(p, field, 0.) - n(o, field, 0.));
                }
                for field in ["scaleX", "scaleY", "alpha"] {
                    p[field] = json!(n(p, field, 1.) / n(o, field, 1.));
                }
                p["flipX"] = json!(p["flipX"] != o["flipX"]);
                p.as_object_mut()
                    .unwrap()
                    .retain(|k, _| !k.starts_with("transformOrigin"));
            }
            tracks.push(track("transform", ms, points));
        }
        if first.at > 0 || end < total {
            let mut keys = vec![];
            if first.at > 0 {
                keys.push(json!({"time":0,"alpha":0,"aaHold":true}));
            }
            keys.push(json!({"time":first.at as f32/total as f32,"alpha":1,"aaHold":true}));
            if end < total {
                keys.push(json!({"time":end as f32/total as f32,"alpha":0,"aaHold":true}));
            }
            tracks.push(track("visibility", ms, keys));
        }
        if !tracks.is_empty() {
            let name = "Animate 时间轴";
            o["animations"] = json!({"xfl":{"id":"xfl","name":name,"duration":ms,"fillMode":"forwards","loop":false,"aaClock":clock,"tracks":tracks}});
            o["initialAnimations"] = json!([{"name":name}]);
        }
        Ok(())
    }
}
