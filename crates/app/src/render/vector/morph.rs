use super::*;

fn xy(p: &V) -> [f32; 2] {
    [n(p, "x", 0.), n(p, "y", 0.)]
}
fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn center(path: &V) -> [f32; 2] {
    let pts = arr(path, "points");
    let count = pts
        .len()
        .saturating_sub(usize::from(path["closed"] == true))
        .max(1);
    let mut sum = [0., 0.];
    for p in pts.iter().take(count) {
        let [x, y] = xy(p);
        sum[0] += x;
        sum[1] += y;
    }
    sum.map(|x| x / count as f32)
}
fn collapse(p: &V, at: [f32; 2]) -> V {
    let mut out = p.clone();
    for (i, pt) in out["points"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .enumerate()
    {
        pt["x"] = json!(at[0]);
        pt["y"] = json!(at[1]);
        if i > 0 {
            pt["cx"] = pt["x"].clone();
            pt["cy"] = pt["y"].clone();
        }
    }
    out
}
fn nearest(pts: &[V], at: [f32; 2]) -> usize {
    pts.iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| distance(xy(a), at).total_cmp(&distance(xy(b), at)))
        .map_or(0, |(i, _)| i)
}
fn ring(pts: &[V], start: usize, backward: bool) -> Vec<V> {
    let len = pts.len() - 1;
    let [x, y] = xy(&pts[start]);
    let mut out = vec![json!({"x":x,"y":y})];
    for j in 0..len {
        let idx = if backward {
            (start + len - 1 - j) % len
        } else {
            (start + j) % len
        };
        let mut p = pts[idx + 1].clone();
        if backward {
            p["x"] = pts[idx]["x"].clone();
            p["y"] = pts[idx]["y"].clone();
        }
        out.push(p);
    }
    out
}
fn area(pts: &[V]) -> f32 {
    pts.windows(2)
        .map(|p| {
            let [x, y] = xy(&p[0]);
            let [u, v] = xy(&p[1]);
            x * v - y * u
        })
        .sum()
}
// Rotate closed contours at the first hint, then subdivide each hint interval
// independently. The original editable endpoints never gain extra nodes.
fn align(a: &mut V, b: &mut V, hints: &[V]) {
    if a["closed"] != true || b["closed"] != true {
        return;
    }
    let (p, q) = (arr(a, "points"), arr(b, "points"));
    if p.len() < 3 || q.len() < 3 {
        return;
    }
    let (la, lb) = (p.len() - 1, q.len() - 1);
    let reverse = area(p) * area(q) < 0.;
    let mut pairs = vec![];
    for h in hints.iter().take(64) {
        let from = xy(h);
        let to = [n(h, "u", 0.), n(h, "v", 0.)];
        let i = nearest(&p[..la], from);
        let j = nearest(&q[..lb], to);
        pairs.push((i, j));
    }
    if pairs.is_empty() && !reverse {
        return;
    }
    let (i, j) = pairs.first().copied().unwrap_or((0, 0));
    let p = ring(p, i, false);
    let q = ring(q, j, reverse);
    let mut stops = pairs
        .into_iter()
        .map(|(u, v)| {
            (
                (u + la - i) % la,
                if reverse {
                    (j + lb - v) % lb
                } else {
                    (v + lb - j) % lb
                },
            )
        })
        .collect::<Vec<_>>();
    stops.sort_unstable();
    stops.push((la, lb));
    let (mut u, mut v) = (0, 0);
    let mut x = vec![p[0].clone()];
    let mut y = vec![q[0].clone()];
    for (r, s) in stops {
        if r <= u || s <= v {
            continue;
        }
        let len = (r - u).max(s - v);
        x.extend(subdivide(&p[u..=r], len).into_iter().skip(1));
        y.extend(subdivide(&q[v..=s], len).into_iter().skip(1));
        (u, v) = (r, s);
    }
    a["points"] = V::Array(x);
    b["points"] = V::Array(y);
}
fn paired(a: &[V], b: &[V], hints: &[V]) -> (Vec<V>, Vec<V>) {
    let sources = a.iter().map(center).collect::<Vec<_>>();
    let targets = b.iter().map(center).collect::<Vec<_>>();
    let mut by_path = vec![vec![]; a.len()];
    for hint in hints.iter().take(64) {
        let mut best = (f32::INFINITY, 0);
        for (i, p) in a.iter().enumerate() {
            let pts = arr(p, "points");
            if let Some(pt) = pts.get(nearest(pts, xy(hint))) {
                let d = distance(xy(pt), xy(hint));
                if d < best.0 {
                    best = (d, i);
                }
            }
        }
        if let Some(list) = by_path.get_mut(best.1) {
            list.push(hint.clone());
        }
    }
    let mut used = vec![false; b.len()];
    let mut left = vec![];
    let mut right = vec![];
    for (i, p) in a.iter().enumerate() {
        let goal = by_path[i].first().map(|h| [n(h, "u", 0.), n(h, "v", 0.)]);
        let idx = if a.len() == b.len() && hints.is_empty() {
            Some(i)
        } else {
            targets
                .iter()
                .enumerate()
                .filter(|(j, _)| !used[*j])
                .min_by(|(_, x), (_, y)| {
                    let pos = goal.unwrap_or(sources[i]);
                    distance(**x, pos).total_cmp(&distance(**y, pos))
                })
                .map(|(j, _)| j)
        };
        let mut p = p.clone();
        let mut q = if let Some(j) = idx {
            used[j] = true;
            b[j].clone()
        } else {
            collapse(&p, sources[i])
        };
        align(&mut p, &mut q, &by_path[i]);
        left.push(p);
        right.push(q);
    }
    for (j, q) in b.iter().enumerate() {
        if !used[j] {
            left.push(collapse(q, targets[j]));
            right.push(q.clone());
        }
    }
    (left, right)
}
pub(super) fn interpolate(a: &V, b: &V, t: f32) -> V {
    let mut out = a.clone();
    let hints = arr(a, "hints");
    let segments = arr(a, "segments");
    for (i, (s, end)) in out["styles"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .zip(arr(b, "styles"))
        .enumerate()
    {
        let mut target = end.clone();
        let (k1, k2) = if s["stroke"] == true {
            ("stroke1", "stroke2")
        } else {
            ("fill1", "fill2")
        };
        let index = n(s, "index", i as f32 + 1.) - 1.;
        let native = segments
            .iter()
            .filter(|seg| {
                n(seg, k1, -1.) == index
                    || n(seg, k2, -1.) == index
                    || (arr(a, "styles").len() == 1 && n(seg, k1, -1.) < 0. && n(seg, k2, -1.) < 0.)
            })
            .collect::<Vec<_>>();
        let (left, right) = if a["useSegments"] == true && !native.is_empty() {
            (
                native.iter().map(|m| m["a"].clone()).collect(),
                native.iter().map(|m| m["b"].clone()).collect(),
            )
        } else {
            paired(arr(s, "paths"), arr(end, "paths"), hints)
        };
        s["paths"] = V::Array(left);
        target["paths"] = V::Array(right);
        mix(s, &target, t);
    }
    out
}

#[test]
fn hints_rotate_reversed_rings_and_pair_contours() {
    let ring = |pts: &[[i32; 2]]| {
        let points = pts
            .iter()
            .map(|&[x, y]| json!({"x":x,"y":y,"cx":x,"cy":y}))
            .collect::<Vec<_>>();
        json!({"points":points,"closed":true})
    };
    let a = ring(&[[0, 0], [10, 0], [10, 10], [0, 10], [0, 0]]);
    let b = ring(&[[20, 0], [20, 10], [30, 10], [30, 0], [20, 0]]);
    let c = ring(&[[60, 0], [70, 0], [70, 10], [60, 10], [60, 0]]);
    let hints = [
        json!({"x":10,"y":0,"u":20,"v":10}),
        json!({"x":0,"y":10,"u":30,"v":0}),
    ];
    let (left, right) = paired(&[a.clone(), c.clone()], &[c, b], &hints);
    assert_eq!(xy(&left[0]["points"][0]), [10., 0.]);
    assert_eq!(xy(&right[0]["points"][0]), [20., 10.]);
    assert_eq!(xy(&right[0]["points"][2]), [30., 0.]);
    assert_eq!(xy(&a["points"][0]), [0., 0.]);
}
