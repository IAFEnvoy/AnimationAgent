//! Fallback for Illustrator-style exports. Keep timeline and symbol boundaries;
//! only adjacent unstyled paths with a common placement can share a draw object.
use super::*;

fn plain(el: Node) -> bool {
    !["name", "blendMode", "visible", "cacheAsBitmap"]
        .iter()
        .any(|k| el.has_attribute(*k))
        && ["color", "filters", "matrix3D"]
            .iter()
            .all(|tag| child(el, tag).is_none())
}
fn flatten<'a>(key: Key<'a>, depth: usize, out: &mut Vec<Key<'a>>) -> Result<()> {
    ensure!(depth < 32 && out.len() < 65536, "静态组展开超限");
    if key.el.has_tag_name("DOMGroup") && plain(key.el) {
        for member in child(key.el, "members")
            .into_iter()
            .flat_map(|n| n.children())
            .filter(|n| n.is_element())
        {
            flatten(
                Key {
                    el: member,
                    matrix: group_member_matrix(member, key.matrix),
                    ..key
                },
                depth + 1,
                out,
            )?;
        }
    } else {
        out.push(key);
    }
    Ok(())
}
fn placement(key: &Key) -> [f32; 6] {
    let Aff(a, b, c, d, e, f) = key.matrix;
    [a, b, c, d, e, f]
}
impl<'a> Builder<'a> {
    pub(super) fn compact_runs(
        &mut self,
        runs: &[(usize, Vec<Key<'a>>)],
        total: u32,
        layer: &mut V,
        clock: &[V],
    ) -> Result<()> {
        let mut pending = Vec::new();
        for (_, run) in runs {
            if run.len() == 1 && !run[0].frame.has_attribute("tweenType") {
                flatten(run[0], self.stack.len(), &mut pending)?;
            } else {
                self.static_draws(&pending, total, layer, clock)?;
                pending.clear();
                self.instance(run, total, layer, clock, 0)?;
            }
        }
        self.static_draws(&pending, total, layer, clock)
    }
    fn static_draws(
        &mut self,
        mut keys: &[Key<'a>],
        total: u32,
        layer: &mut V,
        clock: &[V],
    ) -> Result<()> {
        while let Some(first) = keys.first() {
            let count = keys
                .iter()
                .take(128)
                .take_while(|k| {
                    k.frame == first.frame
                        && k.el.has_tag_name("DOMShape")
                        && plain(k.el)
                        && placement(k) == placement(first)
                })
                .count();
            if count < 2 {
                self.instance(&keys[..1], total, layer, clock, 0)?;
                keys = &keys[1..];
                continue;
            }
            self.spend(count)?;
            let mut styles = vec![];
            let (mut x, mut y, mut r, mut b) = (
                f32::INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
            );
            for k in &keys[..count] {
                let mut part = json!({});
                if self.vector(std::slice::from_ref(k), &mut part)?.is_none() {
                    self.warn("未支持的矢量形状已跳过");
                    continue;
                }
                let v = &mut part["aaVector"];
                let (left, top) = (n(v, "x", 0.), n(v, "y", 0.));
                x = x.min(left);
                y = y.min(top);
                r = r.max(left + n(v, "w", 0.));
                b = b.max(top + n(v, "h", 0.));
                if let V::Array(mut paths) = v["frames"][0]["styles"].take() {
                    styles.append(&mut paths);
                }
            }
            if !styles.is_empty() {
                let (w, h) = (r - x, b - y);
                let mut o = object("prop", "合并矢量路径", 0., 0.);
                o["width"] = json!(w);
                o["height"] = json!(h);
                o["aaVector"] = json!({"x":x,"y":y,"w":w,"h":h,"frames":[{"styles":styles}]});
                self.motion(
                    &mut o,
                    &keys[..1],
                    total,
                    [(x + r) * 0.5, (y + b) * 0.5],
                    clock,
                )?;
                self.attach(layer, o)?;
            }
            keys = &keys[count..];
        }
        Ok(())
    }
}
