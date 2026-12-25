use super::{BitmapCache, V, arr, draw_sized, st};
use crate::render::{Aff, asset, transform::AlphaMap};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
    sync::Arc,
};

// Columns of the final transform include camera, ancestors, shear and rotation.
// Bucket each axis independently so small zoom changes reuse the same texture.
pub(in crate::render) fn projected(m: Aff, [w, h]: [u32; 2], cap: u32) -> [u32; 2] {
    let axis = |x: f32, y: f32| {
        let px = (x * w as f32).hypot(y * h as f32);
        let step = if px < 256. { 16 } else { 128 };
        (((px * 1.25).ceil().clamp(16., cap as f32) as u32).div_ceil(step) * step).min(cap)
    };
    [axis(m.0, m.3), axis(m.1, m.4)]
}

// Position, mask targets and instance ID do not affect local coverage.
pub(in crate::render) fn key(p: &V, o: &V, size: [u32; 2]) -> u64 {
    let mut hash = DefaultHasher::new();
    size.hash(&mut hash);
    for k in [
        "shape",
        "aaVector",
        "_vectorFrom",
        "_vectorTo",
        "_vectorMix",
    ] {
        o[k].hash(&mut hash);
    }
    if o["content"].is_string() && !o["aaVector"].is_object() {
        for field in [
            "aaTextRuns",
            "content",
            "width",
            "height",
            "fontSize",
            "fontFamily",
            "fontWeight",
            "fontStyle",
            "lineHeight",
            "wordWrap",
            "letterSpacing",
            "align",
            "writingMode",
            "strokeThickness",
            "fillType",
            "gradientStops",
            "color",
            "stroke",
        ] {
            o[field].hash(&mut hash);
        }
    }
    if !o["aaVector"].is_object() {
        st(asset(p, o), "url").hash(&mut hash);
    }
    for frame in arr(&o["aaVector"], "frames") {
        for s in arr(frame, "styles")
            .iter()
            .filter(|s| s["kind"] == "BitmapFill")
        {
            st(asset(p, s), "url").hash(&mut hash);
        }
    }
    hash.finish()
}

type Block = [[f32; 4]; 2];
pub(in crate::render) struct Coverage {
    pub(in crate::render) blocks: Arc<Vec<Block>>,
    pub(in crate::render) hit: Option<AlphaMap>,
    used: u64,
}
#[derive(Default)]
pub(in crate::render) struct MaskCache {
    entries: HashMap<u64, Coverage>,
    clock: u64,
    blocks: usize,
}
impl MaskCache {
    pub(in crate::render) fn get(
        &mut self,
        id: u64,
        o: &V,
        size: [u32; 2],
        root: &Path,
        p: &V,
        fills: &mut BitmapCache,
        nested: &Nested,
    ) -> Option<&Coverage> {
        self.clock = self.clock.wrapping_add(1);
        if !self.entries.contains_key(&id) {
            let mut img = source(o, size, root, p, fills)?;
            let mut budget = 48_000_000usize;
            nested.clip(&mut img, root, p, fills, &mut budget)?;
            let len = 1 + img.len().div_ceil(96);
            // Two full frame budgets, plus a hard entry bound for tiny shapes.
            while self.blocks + len > 2_000_000 || self.entries.len() >= 256 {
                let oldest = *self.entries.iter().min_by_key(|(_, v)| v.used)?.0;
                self.blocks -= self.entries.remove(&oldest)?.blocks.len();
            }
            let mut blocks = Vec::with_capacity(len);
            blocks.push([[img.width() as f32, img.height() as f32, 0., 0.], [0.; 4]]);
            // scene.wgsl decodes three alpha bytes per exactly representable f32.
            for chunk in img.as_raw().chunks(96) {
                let mut block = [[0.; 4]; 2];
                for (i, rgba) in chunk.chunks_exact(4).enumerate() {
                    block[i / 12][i / 3 % 4] += ((rgba[3] as u32) << ((i % 3) * 8)) as f32;
                }
                blocks.push(block);
            }
            self.blocks += len;
            self.entries.insert(
                id,
                Coverage {
                    blocks: Arc::new(blocks),
                    hit: AlphaMap::from_image(&img),
                    used: self.clock,
                },
            );
        }
        let entry = self.entries.get_mut(&id)?;
        entry.used = self.clock;
        Some(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn arch() -> V {
        json!({"aaVector":{"w":4,"h":4,"frames":[{"styles":[{"color":"#ffffff","paths":[{"closed":true,"points":[{"x":0,"y":4},{"cx":2,"cy":-4,"x":4,"y":4}]}]}]}]}})
    }
    #[test]
    fn tiny_quadratic_resolves_at_projected_scale() {
        let size = projected(Aff(0., -1., 0., 1., 0., 0.), [200, 400], 4096);
        assert_eq!(size, [512, 256]);
        assert_eq!(
            projected(Aff(50., 0., 0., 0., 50., 0.), [500, 500], 4096),
            [4096; 2]
        );
        let img = draw_sized(
            &arch(),
            size,
            Path::new("."),
            &V::Null,
            &mut BitmapCache::default(),
        )
        .unwrap();
        for x in 10..502 {
            let y = (0..256).find(|&y| img[(x, y)][3] >= 128).unwrap();
            let exact = 256. * (2. * (x as f32 + 0.5) / 512. - 1.).powi(2);
            assert!((y as f32 - exact).abs() < 2., "{x}: {y} vs {exact}");
        }
    }
    #[test]
    fn masks_reuse_local_coverage_and_invalidate_independently() {
        let mut cache = MaskCache::default();
        let mut fills = BitmapCache::default();
        let mut a = arch();
        let size = [61, 37];
        let p = &V::Null;
        let first = key(p, &a, size);
        let mut load = |o: &V| {
            cache
                .get(
                    key(p, o, size),
                    o,
                    size,
                    Path::new("."),
                    p,
                    &mut fills,
                    &Nested::default(),
                )
                .unwrap()
                .blocks
                .as_ptr()
        };
        let original = load(&a);
        a["x"] = json!(99);
        a["id"] = json!("copy");
        assert_eq!(original, load(&a));
        a["aaVector"]["frames"][0]["styles"][0]["paths"][0]["points"][1]["cy"] = json!(0);
        assert_ne!(original, load(&a));
        assert_eq!(original, load(&arch()));
        assert_eq!(cache.entries.len(), 2);
        assert!(cache.entries[&first].hit.is_some());
        assert_ne!(first, key(p, &arch(), [122, 74]));
        let mut pose = arch();
        pose["_vectorMix"] = json!(0.5);
        assert_ne!(first, key(p, &pose, size));
        let bitmap = json!({"refId":"a"});
        let project = |url: &str| json!({"assets":{"props":[{"id":"a","url":url}]}});
        assert_ne!(
            key(&project("a.png"), &bitmap, size),
            key(&project("b.png"), &bitmap, size)
        );
    }

    #[test]
    fn gpu_intersecting_masks_follow_edits_and_seek() -> anyhow::Result<()> {
        use crate::render::Renderer;
        let root = Path::new(".");
        let mut gpu = Renderer::headless(64, 64)?;
        let shape = arch();
        let mut scene = json!({"setup":{"camera":{"x":32,"y":32,"width":64,"height":64},"objects":[
            {"id":"bg","type":"prop","x":32,"y":32,"width":64,"height":64,"color":"#0000ff"},
            {"id":"fg","type":"prop","x":32,"y":32,"width":64,"height":64,"color":"#ff0000","zIndex":1},
            {"id":"a","type":"mask","x":32,"y":32,"width":64,"height":64,"targetIds":["fg"],"aaVector":shape["aaVector"]},
            {"id":"b","type":"mask","x":32,"y":32,"width":64,"height":64,"targetIds":["fg"],"aaVector":shape["aaVector"]}
        ]}});
        let mut draw = |s: &V, t: f32, visible: bool| -> anyhow::Result<Vec<u8>> {
            gpu.draw_scene(root, &V::Null, s, t, false);
            let pixels = gpu.pixels()?;
            let i = (16 * 64 + 32) * 4;
            assert_eq!(
                pixels[i..i + 3],
                if visible { [255, 0, 0] } else { [0, 0, 255] }
            );
            assert_eq!(
                gpu.hits
                    .iter()
                    .find(|h| h.id == "fg")
                    .unwrap()
                    .covers(0.5, 0.25),
                visible
            );
            Ok(pixels)
        };
        let first = draw(&scene, 0., true)?;
        scene["setup"]["objects"][3]["aaVector"]["frames"][0]["styles"][0]["paths"][0]["points"]
            [1]["cy"] = json!(0);
        draw(&scene, 100., false)?;
        scene["setup"]["objects"][3]["aaVector"] = shape["aaVector"].clone();
        assert_eq!(first, draw(&scene, 0., true)?);
        assert_eq!(gpu.mask_cache.entries.len(), 2);
        gpu.clear();
        assert!(gpu.mask_cache.entries.is_empty());
        Ok(())
    }
}
// An XFL mask layer is a union of contours. Only the affected contour is
// intersected with its inner layers, before that outer union is evaluated.
#[derive(Default)]
pub(in crate::render) struct Nested<'a> {
    groups: std::collections::BTreeMap<(bool, &'a str), Vec<(&'a V, Aff, Nested<'a>)>>,
    blocked: bool,
}
impl<'a> Nested<'a> {
    pub(in crate::render) fn build(
        outer: &'a V,
        objects: &[V],
        active: &[(&'a V, Vec<(&str, &str)>)],
        world: &impl Fn(&V) -> (Aff, Aff, f32),
    ) -> Self {
        fn visit<'a>(
            outer: &'a V,
            objects: &[V],
            active: &[(&'a V, Vec<(&str, &str)>)],
            world: &impl Fn(&V) -> (Aff, Aff, f32),
            stack: &mut Vec<&'a str>,
            budget: &mut usize,
        ) -> Nested<'a> {
            let mut result = Nested::default();
            let id = st(outer, "id");
            if stack.len() >= 12 || stack.contains(&id) || *budget == 0 {
                result.blocked = true;
                return result;
            }
            *budget -= 1;
            stack.push(id);
            let base = world(outer).0;
            for &(child, ref targets) in active {
                if child["type"] != "mask"
                    || !targets
                        .iter()
                        .any(|(_, target)| crate::timeline::within(objects, outer, target))
                {
                    continue;
                }
                let layer = super::super::frame::mask_layer(objects, child);
                let key = (layer.is_some(), layer.unwrap_or_else(|| st(child, "id")));
                let parts = result.groups.entry(key).or_default();
                let (transform, _, opacity) = world(child);
                if opacity <= 0. || super::n(child, "alpha", 1.) <= 0. {
                    continue;
                }
                if *budget == 0 {
                    result.blocked = true;
                    break;
                }
                let inner = visit(child, objects, active, world, stack, budget);
                parts.push((child, transform.inv().mul(base), inner));
            }
            stack.pop();
            result
        }
        visit(outer, objects, active, world, &mut Vec::new(), &mut 128)
    }
    pub(in crate::render) fn active(&self) -> bool {
        self.blocked || !self.groups.is_empty()
    }
    pub(in crate::render) fn cache_key(&self, p: &V, o: &V, size: [u32; 2]) -> u64 {
        let base = key(p, o, size);
        if !self.active() {
            return base;
        }
        let mut hash = DefaultHasher::new();
        base.hash(&mut hash);
        self.blocked.hash(&mut hash);
        for parts in self.groups.values() {
            parts.len().hash(&mut hash);
            for (child, m, inner) in parts {
                inner.cache_key(p, child, size).hash(&mut hash);
                [m.0, m.1, m.2, m.3, m.4, m.5]
                    .map(f32::to_bits)
                    .hash(&mut hash);
            }
        }
        hash.finish()
    }
    fn clip(
        &self,
        img: &mut image::RgbaImage,
        root: &Path,
        p: &V,
        fills: &mut BitmapCache,
        budget: &mut usize,
    ) -> Option<()> {
        if self.blocked {
            img.fill(0);
            return Some(());
        }
        let (w, h) = img.dimensions();
        for parts in self.groups.values() {
            let mut union = image::GrayImage::new(w, h);
            for (child, m, inner) in parts {
                *budget = budget.checked_sub(w as usize * h as usize)?;
                let mut src = source(child, [w, h], root, p, fills)?;
                inner.clip(&mut src, root, p, fills, budget)?;
                for (x, y, alpha) in union.enumerate_pixels_mut() {
                    let [u, v] = m.xy(
                        (x as f32 + 0.5) / w as f32 - 0.5,
                        (y as f32 + 0.5) / h as f32 - 0.5,
                    );
                    if u.abs() <= 0.5 && v.abs() <= 0.5 {
                        let sx = (((u + 0.5) * src.width() as f32) as u32).min(src.width() - 1);
                        let sy = (((v + 0.5) * src.height() as f32) as u32).min(src.height() - 1);
                        alpha[0] = alpha[0].max(src[(sx, sy)][3]);
                    }
                }
            }
            for (px, a) in img.pixels_mut().zip(union.pixels()) {
                px[3] = ((px[3] as u16 * a[0] as u16 + 127) / 255) as u8;
            }
        }
        Some(())
    }
}
fn source(
    o: &V,
    [w, h]: [u32; 2],
    root: &Path,
    p: &V,
    fills: &mut BitmapCache,
) -> Option<image::RgbaImage> {
    if o["type"] == "mask"
        && !o["aaVector"].is_object()
        && !o["content"].is_string()
        && st(o, "refId").is_empty()
    {
        let ellipse = o["shape"] == "ellipse";
        return Some(image::RgbaImage::from_fn(w, h, |x, y| {
            let u = (x as f32 + 0.5) / w as f32 - 0.5;
            let v = (y as f32 + 0.5) / h as f32 - 0.5;
            image::Rgba([
                255,
                255,
                255,
                if !ellipse || u * u + v * v <= 0.25 {
                    255
                } else {
                    0
                },
            ])
        }));
    }
    draw_sized(o, [w, h], root, p, fills)
}

#[cfg(test)]
mod nested_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn glyph_mask_keeps_holes_and_changes_with_text() {
        let mut mask = json!({"type":"mask","content":"口","width":96,"height":96,"fontSize":64,"strokeThickness":0});
        let size = [96, 96];
        let load = |o: &V| {
            source(
                o,
                size,
                Path::new("."),
                &V::Null,
                &mut BitmapCache::default(),
            )
            .unwrap()
        };
        let glyph = load(&mask);
        assert_eq!(glyph[(0, 0)][3], 0);
        assert!(glyph.pixels().any(|p| p[3] > 128));
        let initial = key(&V::Null, &mask, size);
        mask["content"] = json!("");
        assert_ne!(initial, key(&V::Null, &mask, size));
        assert!(load(&mask).pixels().all(|p| p[3] == 0));
    }

    #[test]
    fn nested_union_then_intersection_and_cycle_guard() {
        let objects = vec![
            json!({"type":"mask","id":"outer","parentId":"layer"}),
            json!({"type":"mask","id":"left","parentId":"sides","aaMaskGroup":"sides"}),
            json!({"type":"mask","id":"right","parentId":"sides","aaMaskGroup":"sides"}),
            json!({"type":"mask","id":"bar"}),
            json!({"type":"composite","id":"layer"}),
            json!({"type":"composite","id":"sides"}),
        ];
        let world = |o: &V| {
            let identity = Aff(1., 0., 0., 0., 1., 0.);
            let matrix = match st(o, "id") {
                "left" => Aff(0.25, 0., -0.375, 0., 1., 0.),
                "right" => Aff(0.25, 0., 0.375, 0., 1., 0.),
                "bar" => Aff(1., 0., 0., 0., 0.5, 0.),
                _ => identity,
            };
            (matrix, identity, 1.)
        };
        let mut active = vec![
            (&objects[1], vec![("", "layer")]),
            (&objects[2], vec![("", "layer")]),
            (&objects[3], vec![("", "outer")]),
        ];
        let render = |tree: Nested<'_>| {
            let mut img = image::RgbaImage::from_pixel(32, 32, image::Rgba([255; 4]));
            tree.clip(
                &mut img,
                Path::new("."),
                &V::Null,
                &mut BitmapCache::default(),
                &mut 1_000_000,
            )
            .unwrap();
            img
        };
        let tree = Nested::build(&objects[0], &objects, &active, &world);
        let img = render(tree);
        for (x, y, alpha) in [(2, 16, 255), (29, 16, 255), (16, 16, 0), (2, 3, 0)] {
            assert_eq!(img[(x, y)][3], alpha);
        }
        let mut detached = objects.clone();
        detached[2]["parentId"] = V::Null;
        let detached_links = [
            (&detached[1], vec![("", "layer")]),
            (&detached[2], vec![("", "layer")]),
            (&detached[3], vec![("", "outer")]),
        ];
        let clipped = render(Nested::build(
            &detached[0],
            &detached,
            &detached_links,
            &world,
        ));
        assert!(clipped.pixels().all(|p| p[3] == 0));
        active.push((&objects[0], vec![("", "bar")]));
        let blocked = render(Nested::build(&objects[0], &objects, &active, &world));
        assert!(blocked.pixels().all(|p| p[3] == 0));
    }
}

#[test]
fn gpu_nested_mask_clips_pixels_and_picking_after_motion() -> anyhow::Result<()> {
    use serde_json::json;
    let mut gpu = crate::render::Renderer::headless(64, 64)?;
    let mut scene = json!({"setup":{"camera":{"x":32,"y":32,"width":64,"height":64},"objects":[
        {"id":"bg","type":"prop","x":32,"y":32,"width":64,"height":64,"color":"#0000ff"},
        {"id":"fg","type":"prop","x":32,"y":32,"width":64,"height":64,"color":"#ff0000","zIndex":1},
        {"id":"outer","type":"mask","x":32,"y":32,"width":64,"height":64,"targetIds":["fg"]},
        {"id":"inner","type":"mask","x":16,"y":32,"width":32,"height":64,"targetIds":["outer"]}
    ]}});
    for center in [16, 48, 16] {
        scene["setup"]["objects"][3]["x"] = json!(center);
        gpu.draw_scene(Path::new("."), &V::Null, &scene, 0., false);
        let pixels = gpu.pixels()?;
        let hit = gpu.hits.iter().find(|h| h.id == "fg").unwrap();
        for x in [16usize, 48] {
            let index = (32 * 64 + x) * 4;
            let visible = x == center;
            assert_eq!(hit.covers(x as f32 / 64., 0.5), visible);
            assert_eq!(
                &pixels[index..index + 3],
                if visible { &[255, 0, 0] } else { &[0, 0, 255] }
            );
        }
    }
    Ok(())
}
