//! Locate intersections by recursively bounding quadratic subcurves in parameter
//! space. Split the original control polygons without flattening the artwork.
use super::*;
type Point = [f64; 2];
type Curve = [Point; 3];
fn lerp(a: Point, b: Point, t: f64) -> Point {
    [0, 1].map(|i| a[i] + (b[i] - a[i]) * t)
}
fn split([a, c, b]: Curve, t: f64) -> [Curve; 2] {
    let (l, r) = (lerp(a, c, t), lerp(c, b, t));
    let m = lerp(l, r, t);
    [[a, l, m], [m, r, b]]
}
fn read(pair: &[V]) -> Curve {
    let xy = |p: &V| [n(p, "x", 0.) as f64, n(p, "y", 0.) as f64];
    let b = xy(&pair[1]);
    [
        xy(&pair[0]),
        [
            n(&pair[1], "cx", b[0] as f32) as f64,
            n(&pair[1], "cy", b[1] as f32) as f64,
        ],
        b,
    ]
}
fn bounds(c: Curve) -> [[f64; 2]; 2] {
    [0, 1].map(|i| {
        [
            c[0][i].min(c[1][i]).min(c[2][i]),
            c[0][i].max(c[1][i]).max(c[2][i]),
        ]
    })
}
fn cross(a: Point, b: Point, c: Point) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}
fn roots(a: Curve, b: Curve, budget: &mut usize) -> Option<Vec<[f64; 2]>> {
    let mut hits = vec![];
    if a == b || a == [b[2], b[1], b[0]] {
        return Some(hits);
    }
    let axis = if a[0] != a[2] { a[2] } else { a[1] };
    if axis == a[0]
        || b[0] == b[1] && b[1] == b[2]
        || cross(a[0], axis, a[1]) == 0. && b.iter().all(|&p| cross(a[0], axis, p) == 0.)
    {
        return Some(hits);
    }
    let mut stack = vec![(a, b, 0., 0., 1.)];
    while let Some((p, q, u, v, dt)) = stack.pop() {
        *budget = budget.checked_sub(1)?;
        let (x, y) = (bounds(p), bounds(q));
        if (0..2).any(|i| x[i][1] < y[i][0] || y[i][1] < x[i][0]) {
            continue;
        }
        if dt <= 1e-8 {
            // Refine transverse intersections so the two split points agree
            // even near zero, where rounding to f32 alone is insufficient.
            let (mut t, mut s) = (u + dt * 0.5, v + dt * 0.5);
            for _ in 0..3 {
                let eval = |c: Curve, t: f64| {
                    let [_, l, p] = split(c, t)[0];
                    let r = lerp(c[1], c[2], t);
                    (p, [2. * (r[0] - l[0]), 2. * (r[1] - l[1])])
                };
                let ((x, dx), (y, dy)) = (eval(a, t), eval(b, s));
                let det = cross([0.; 2], dx, dy);
                if det.abs() < 1e-14 {
                    break;
                }
                let delta = [y[0] - x[0], y[1] - x[1]];
                t += cross([0.; 2], delta, dy) / det;
                s += cross([0.; 2], delta, dx) / det;
            }
            if (t - u).abs() <= dt * 2. && (s - v).abs() <= dt * 2. {
                hits.push([t, s]);
            }
            continue;
        }
        let half = dt * 0.5;
        for (i, l) in split(p, 0.5).into_iter().enumerate() {
            for (j, r) in split(q, 0.5).into_iter().enumerate() {
                stack.push((l, r, u + i as f64 * half, v + j as f64 * half, half));
            }
        }
    }
    Some(hits)
}

// A budget failure leaves the entire pose untouched, including source morph data.
pub(crate) fn split_crossings(frame: &mut V) -> Result<usize, &'static str> {
    let curves: Vec<_> = arr(frame, "styles")
        .iter()
        .flat_map(|s| arr(s, "paths"))
        .flat_map(|p| arr(p, "points").windows(2).map(read))
        .take(2049)
        .collect();
    if curves.len() > 2048 {
        return Err("当前姿态超过 2048 段，未修改");
    }
    let mut cuts = vec![Vec::<f64>::new(); curves.len()];
    let mut budget = 2_500_000;
    for (i, &a) in curves.iter().enumerate() {
        for (j, &b) in curves[..i].iter().enumerate() {
            for [t, u] in roots(a, b, &mut budget).ok_or("交点计算超出预算，未修改")? {
                for (index, time) in [(i, t), (j, u)] {
                    if time > 1e-6 && time < 1. - 1e-6 {
                        cuts[index].push(time);
                    }
                }
            }
        }
    }
    let mut count = 0;
    for times in &mut cuts {
        times.sort_by(f64::total_cmp);
        times.dedup_by(|x, y| (*x - *y).abs() < 1e-6);
        count += times.len();
    }
    if count == 0 {
        return Ok(0);
    }
    if count > 8192 {
        return Err("新增节点超过 8192 个，未修改");
    }
    let mut it = curves.into_iter().zip(cuts);
    for style in frame["styles"].as_array_mut().into_iter().flatten() {
        for path in style["paths"].as_array_mut().into_iter().flatten() {
            let Some(points) = path["points"].as_array_mut() else {
                continue;
            };
            let mut out = Vec::new();
            for (index, mut p) in points.drain(..).enumerate() {
                if index > 0 {
                    let (mut curve, times) = it.next().unwrap();
                    let mut prev = 0.;
                    for time in times {
                        let [left, right] = split(curve, (time - prev) / (1. - prev));
                        let [_, [cx, cy], [x, y]] = left;
                        out.push(json!({"x":x as f32,"y":y as f32,"cx":cx as f32,"cy":cy as f32}));
                        curve = right;
                        prev = time;
                    }
                    if prev > 0. {
                        p["cx"] = json!(curve[1][0] as f32);
                        p["cy"] = json!(curve[1][1] as f32);
                    }
                }
                out.push(p);
            }
            *points = out;
        }
    }
    if frame["segments"].is_array() {
        frame["useSegments"] = json!(false);
    }
    Ok(count)
}

#[test]
fn two_interior_roots_preserve_beziers_and_ignore_duplicates() {
    let mut frame = json!({"styles":[{"paths":[{"points":[{"x":0,"y":0},{"cx":4,"cy":8,"x":8,"y":0}]},{"points":[{"x":0,"y":3},{"cx":4,"cy":3,"x":8,"y":3}]}]}]});
    assert_eq!(split_crossings(&mut frame), Ok(4));
    let p = &frame["styles"][0]["paths"][0]["points"];
    for (i, x) in [(1usize, 2.), (2, 6.)] {
        assert!((n(&p[i], "x", 0.) - x).abs() < 0.0001);
        assert!((n(&p[i], "y", 0.) - 3.).abs() < 0.0001);
    }
    assert!((n(&p[1], "cy", 0.) - 2.).abs() < 0.0001);
    assert_eq!(split_crossings(&mut frame), Ok(0));
}

#[test]
fn tangent_endpoint_and_coincident_edges() {
    let arch = [[0., 0.], [4., 8.], [8., 0.]];
    let tangent = [[0., 4.], [4., 4.], [8., 4.]];
    let hits = roots(arch, tangent, &mut 10000).unwrap();
    assert!(
        !hits.is_empty()
            && hits
                .iter()
                .all(|[u, v]| (u - 0.5).abs() < 1e-6 && (v - 0.5).abs() < 1e-6)
    );
    assert!(
        roots(arch, [arch[2], arch[1], arch[0]], &mut 100)
            .unwrap()
            .is_empty()
    );
    let mut frame = json!({"styles":[{"paths":[{"points":[{"x":0},{"x":4}]},{"points":[{"x":4},{"x":4,"y":4}]}]}]});
    assert_eq!(split_crossings(&mut frame), Ok(0));
}
