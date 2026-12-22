use super::*;
use crate::render::{Aff, Hit};

pub(in crate::desktop) enum Drag {
    Single(u8, Aff, f32, f32, f32),
    Joint(Selection, u8, Pos2),
}

pub(super) fn bounds(hit: &Hit, rect: Rect) -> Rect {
    let mut b = Rect::NOTHING;
    for x in [-0.5, 0.5] {
        for y in [-0.5, 0.5] {
            b.extend_with(rect.min + rect.size() * e::Vec2::from(hit.transform.xy(x, y)));
        }
    }
    b
}

fn marks(r: Rect, axis: usize) -> [f32; 3] {
    [r.min[axis], r.center()[axis], r.max[axis]]
}

fn closest(moving: [f32; 3], targets: impl Iterator<Item = f32>) -> Option<(f32, f32)> {
    targets
        .flat_map(|t| moving.map(|m| (t - m, t)))
        .filter(|(d, _)| d.abs() <= 5.)
        .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
}

pub(super) fn safe_rects(rect: Rect) -> [Rect; 2] {
    [0.05, 0.1].map(|m| rect.shrink2(rect.size() * m))
}

struct Member {
    id: String,
    parent: Aff,
    local: Aff,
    pos: [f32; 2],
}

pub(in crate::desktop) struct Selection {
    frame: Rect,
    members: Vec<Member>,
    targets: Vec<Rect>,
}

fn parent_world(objects: &[V], o: &V) -> Aff {
    objects
        .iter()
        .position(|p| p["id"] == o["parentId"] && !st(o, "parentId").is_empty())
        .map(|i| crate::timeline::world_transform(objects, i))
        .unwrap_or(Aff(1., 0., 0., 0., 1., 0.))
}
fn valid(a: Aff) -> bool {
    (a.0 * a.4 - a.1 * a.3).abs() > 1e-14
}

impl Selection {
    pub(super) fn capture(
        objects: &[V],
        ids: &BTreeSet<String>,
        hits: &[Hit],
        rect: Rect,
        safe: bool,
    ) -> Option<Self> {
        let mut frame = Rect::NOTHING;
        let mut targets = vec![rect];
        if safe {
            targets.extend(safe_rects(rect));
        }
        let mut members = vec![];
        let screen = Aff(rect.width(), 0., rect.left(), 0., rect.height(), rect.top());
        // Walk each hit's ancestry once. A selected parent already moves its children.
        let by_id: std::collections::HashMap<_, _> =
            objects.iter().map(|o| (st(o, "id"), o)).collect();
        for hit in hits {
            let Some(&o) = by_id.get(hit.id.as_str()) else {
                continue;
            };
            let mut root = None;
            let mut node = o;
            for _ in 0..objects.len() {
                if let Some(id) = ids.get(st(node, "id")) {
                    if root.is_some() {
                        return None;
                    }
                    root = Some(id);
                }
                let parent = st(node, "parentId");
                if parent.is_empty() {
                    break;
                }
                let Some(&next) = by_id.get(parent) else {
                    break;
                };
                node = next;
            }
            let Some(root) = root else {
                targets.push(bounds(hit, rect));
                continue;
            };
            frame = frame.union(bounds(hit, rect));
            if members.iter().any(|m: &Member| m.id == *root) {
                continue;
            }
            let obj = by_id[root.as_str()];
            let mut parent = screen.mul(hit.parent);
            if hit.id != *root {
                let leaf = parent_world(objects, o);
                if !valid(leaf) {
                    return None;
                }
                parent = parent.mul(leaf.inv()).mul(parent_world(objects, obj));
            }
            if !valid(parent) {
                return None;
            }
            members.push(Member {
                id: root.clone(),
                parent,
                local: Aff::local(obj),
                pos: [n(obj, "x", 0.), n(obj, "y", 0.)],
            });
        }
        (members.len() == ids.len() && !members.is_empty()).then_some(Self {
            frame,
            members,
            targets,
        })
    }
    pub(super) fn handles(&self, paint: &e::Painter, origin: Option<Pos2>) -> Option<u8> {
        let r = self.frame;
        let stroke = Stroke::new(1.5, MINT);
        paint.rect_stroke(r, 0., stroke, e::StrokeKind::Outside);
        let rotate = r.center_top() - vec2(0., 24.);
        paint.line_segment([r.center_top(), rotate], stroke);
        paint.circle_filled(rotate, 5., LILAC);
        let mut op = None;
        for (i, p) in [
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
            r.center_top(),
            r.right_center(),
            r.center_bottom(),
            r.left_center(),
            rotate,
        ]
        .into_iter()
        .enumerate()
        {
            if i < 8 {
                paint.circle_filled(p, 4., MINT);
            }
            if origin.is_some_and(|q| q.distance(p) < 8.) {
                op = Some(match i {
                    0..=3 => 1,
                    8 => 2,
                    5 | 7 => 4,
                    _ => 5,
                });
            }
        }
        op
    }
    pub(super) fn apply(
        &self,
        doc: &mut Document,
        op: u8,
        start: Pos2,
        end: Pos2,
        mods: e::Modifiers,
        paint: &e::Painter,
    ) {
        let mut delta = end - start;
        if op == 0 && !mods.alt {
            let moved = self.frame.translate(delta);
            for axis in 0..2 {
                if let Some((shift, line)) = closest(
                    marks(moved, axis),
                    self.targets.iter().flat_map(|r| marks(*r, axis)),
                ) {
                    delta[axis] += shift;
                    let stroke = Stroke::new(1., LILAC);
                    let area = self.targets[0];
                    if axis == 0 {
                        paint.vline(line, area.y_range(), stroke);
                    } else {
                        paint.hline(area.x_range(), line, stroke);
                    }
                }
            }
        }
        let change = around(self.frame.center(), start, end, op, mods.shift);
        for m in &self.members {
            let Some(i) = doc.objs().iter().position(|o| o["id"] == m.id) else {
                continue;
            };
            let o = &mut doc.scene_mut()["setup"]["objects"][i];
            let inv = m.parent.inv();
            if op == 0 {
                o["x"] = json!(m.pos[0] + inv.0 * delta.x + inv.1 * delta.y);
                o["y"] = json!(m.pos[1] + inv.3 * delta.x + inv.4 * delta.y);
            } else {
                inv.mul(change).mul(m.parent).mul(m.local).apply_to(o);
            }
        }
    }
}
fn around(c: Pos2, start: Pos2, end: Pos2, op: u8, shift: bool) -> Aff {
    let a = start - c;
    let b = end - c;
    let linear = if op == 2 {
        let mut angle = b.angle() - a.angle();
        if shift {
            let step = std::f32::consts::PI / 12.;
            angle = (angle / step).round() * step;
        }
        let (s, k) = angle.sin_cos();
        Aff(k, -s, 0., s, k, 0.)
    } else {
        let ratio = |x: f32, y: f32| {
            if x.abs() < 0.001 {
                1.
            } else {
                (y / x).max(0.01)
            }
        };
        let x = if op == 5 { 1. } else { ratio(a.x, b.x) };
        let y = if op == 4 {
            1.
        } else if shift && op == 1 {
            x
        } else {
            ratio(a.y, b.y)
        };
        Aff(x, 0., 0., 0., y, 0.)
    };
    Aff(1., 0., c.x, 0., 1., c.y)
        .mul(linear)
        .mul(Aff(1., 0., -c.x, 0., 1., -c.y))
}

#[test]
fn axis_scale_and_rotation_keep_joint_center() {
    let c = Pos2::new(10., 20.);
    let a = c + vec2(10., 0.);
    let x = around(c, a, c + vec2(20., 12.), 4, false);
    assert_eq!(x.xy(12., 24.), [14., 24.]);
    let y = around(c, c + vec2(0., 10.), c + vec2(3., 5.), 5, false);
    assert_eq!(y.xy(12., 24.), [12., 22.]);
    let r = around(c, a, c + vec2(0., 10.), 2, true);
    let [u, v] = r.xy(20., 20.);
    assert!((u - 10.).abs() < 0.001 && (v - 30.).abs() < 0.001);
}
#[test]
fn snap_uses_nearest_screen_mark_and_safe_insets() {
    let rect = Rect::from_min_size(Pos2::new(10., 20.), vec2(200., 100.));
    let [action, title] = safe_rects(rect);
    assert_eq!(action.left(), 20.);
    assert_eq!(title.top(), 30.);
    assert_eq!(
        closest([18., 28., 38.], [20., 29.].into_iter()),
        Some((1., 29.))
    );
    assert_eq!(closest([18., 28., 38.], [44.].into_iter()), None);
}

#[test]
fn selection_excludes_members_from_guides_and_rejects_double_transform() {
    let objects = [
        json!({"id":"a","parentId":"root"}),
        json!({"id":"b"}),
        json!({"id":"root"}),
    ];
    let hits = ["a", "b"].map(|id| {
        serde_json::from_value::<Hit>(json!({
            "id":id,"parent":[1,0,0,0,1,0],"transform":[0.2,0,0.5,0,0.2,0.5]
        }))
        .unwrap()
    });
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(100., 100.));
    let mut ids = BTreeSet::from(["a".to_owned(), "b".to_owned()]);
    let selection = Selection::capture(&objects, &ids, &hits, rect, true).unwrap();
    assert_eq!(selection.targets.len(), 3);
    assert_eq!(selection.members.len(), 2);
    ids.insert("root".to_owned());
    assert!(Selection::capture(&objects, &ids, &hits, rect, false).is_none());
}

#[test]
fn distribute_selected_centers_preserves_endpoints_and_other_layers() {
    let mut doc = Document::default();
    doc.p = json!({"episodes":[{"scenes":[{"setup":{"objects":[
        {"id":"a","x":10},{"id":"b","x":24},{"id":"c","x":110},{"id":"d","x":45}
    ]}}]}]});
    let ids = BTreeSet::from(["a".into(), "b".into(), "c".into()]);
    crate::workbench::arrange(&mut doc, &ids, 0, 3).unwrap();
    assert_eq!(
        doc.objs().iter().map(|o| n(o, "x", 0.)).collect::<Vec<_>>(),
        [10., 60., 110., 45.]
    );
}
