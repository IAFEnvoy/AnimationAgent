//! Lower XFL timelines into editable native composites and relative animation tracks.
mod morph;
mod shape;
mod tween;
use super::*;
use crate::{
    document::object,
    render::Aff,
    timeline::{arr, n},
};
use std::collections::{BTreeMap, BTreeSet};
type Node<'a> = roxmltree::Node<'a, 'a>;
const LIMIT: usize = 4096;
const ID: Aff = Aff(1., 0., 0., 0., 1., 0.);
fn child<'a>(x: Node<'a>, tag: &str) -> Option<Node<'a>> {
    x.children().find(|c| c.has_tag_name(tag))
}
fn num(x: Node, k: &str, d: f32) -> f32 {
    x.attribute(k)
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|n| n.is_finite() && n.abs() < 1e8)
        .unwrap_or(d)
}
fn element_matrix(x: Node) -> Option<Aff> {
    let m = child(x, "matrix").and_then(|m| child(m, "Matrix"))?;
    Some(Aff(
        num(m, "a", 1.),
        num(m, "c", 0.),
        num(m, "tx", 0.),
        num(m, "b", 0.),
        num(m, "d", 1.),
        num(m, "ty", 0.),
    ))
}
fn matrix(x: Node) -> Aff {
    element_matrix(x).unwrap_or(ID)
}
// An explicit member matrix is already in the timeline's coordinate space.
// Only members without one inherit the composed DOMGroup matrices.
fn group_member_matrix(el: Node, inherited: Aff) -> Aff {
    if el.has_tag_name("DOMGroup") {
        inherited.mul(matrix(el))
    } else {
        element_matrix(el).unwrap_or(inherited)
    }
}
fn extent(t: Node) -> u32 {
    child(t, "layers")
        .into_iter()
        .flat_map(|v| v.children())
        .filter_map(|l| child(l, "frames"))
        .flat_map(|f| f.children())
        .filter(|f| f.has_tag_name("DOMFrame"))
        .map(|f| num(f, "index", 0.) as u32 + num(f, "duration", 1.).max(1.) as u32)
        .max()
        .unwrap_or(1)
}
pub struct Stage {
    pub selected: bool,
    pub title: String,
    pub fps: f32,
    pub frames: u32,
    pub width: f32,
    pub height: f32,
    pub notes: BTreeSet<String>,
    pub scene: V,
    pub(super) assets: Batch,
}
impl Stage {
    pub fn exportable(&self) -> bool {
        (2.0..=7680.).contains(&self.width)
            && (2.0..=4320.).contains(&self.height)
            && self.width % 2. == 0.
            && self.height % 2. == 0.
            && (1.0..=120.).contains(&self.fps)
    }
}
// Bitmap styles use the same asset IDs as ordinary instances.
fn bitmap_refs(scene: &mut V) -> Vec<&mut V> {
    let mut refs = vec![];
    for obj in scene["setup"]["objects"].as_array_mut().unwrap() {
        if obj["aaVector"].is_object() {
            for frame in obj["aaVector"]["frames"]
                .as_array_mut()
                .into_iter()
                .flatten()
            {
                refs.extend(
                    frame["styles"]
                        .as_array_mut()
                        .into_iter()
                        .flatten()
                        .filter(|s| s["kind"] == "BitmapFill"),
                );
            }
        } else {
            refs.push(obj);
        }
    }
    refs
}
impl Batch {
    pub fn commit_stages(&self, d: &mut Document, settings: bool) -> Result<usize> {
        let selected: Vec<_> = self.stages.iter().filter(|s| s.selected).collect();
        let first = selected.first().context("请选择场景")?;
        if settings {
            ensure!(
                first.exportable(),
                "源尺寸或帧率超出导出范围，请保留现有工程设置"
            );
        }
        let mut assets = Batch::default();
        let mut scenes = vec![];
        let mut slots = HashMap::new();
        for stage in &selected {
            let mut scene = stage.scene.clone();
            for o in bitmap_refs(&mut scene) {
                if let Some(key) = o.as_object_mut().unwrap().remove("aaStageBitmap") {
                    let it = &stage.assets.items[key.as_u64().context("位图索引异常")? as usize];
                    let image = &it.frames[0].image;
                    let ptr = Arc::as_ptr(image);
                    if let std::collections::hash_map::Entry::Vacant(e) = slots.entry(ptr) {
                        e.insert(assets.items.len());
                        assets.items.push(Item {
                            name: it.name.clone(),
                            thumb: RgbaImage::new(0, 0),
                            frames: vec![Frame {
                                image: image.clone(),
                                ms: 100.,
                            }],
                            origin: "FLA/XFL".into(),
                            checked: true,
                            layer: None,
                        });
                    }
                    o["aaStageRef"] = json!(slots[&ptr]);
                }
            }
            scenes.push(scene);
        }
        let base = arr(&d.p["assets"], "props").len();
        if !assets.items.is_empty() {
            assets.commit(d, "prop", false, 10.)?;
        }
        if settings {
            d.p["meta"]["resolution"] = json!({"w":first.width as u32,"h":first.height as u32});
            d.p["meta"]["fps"] = json!(first.fps);
        }
        let ep = d.ep;
        let idx = arr(&d.p["episodes"][ep], "scenes").len();
        for mut scene in scenes {
            for o in bitmap_refs(&mut scene) {
                if let Some(key) = o.as_object_mut().unwrap().remove("aaStageRef") {
                    o["refId"] =
                        d.p["assets"]["props"][base + key.as_u64().unwrap() as usize]["id"].clone();
                }
            }
            push(&mut d.p["episodes"][ep], "scenes", scene);
        }
        d.select(ep, idx);
        Ok(selected.len())
    }
}
struct Builder<'a> {
    symbols: &'a HashMap<String, Node<'a>>,
    pics: &'a HashMap<String, Pic>,
    indices: HashMap<String, usize>,
    objects: Vec<V>,
    stage: Stage,
    stack: Vec<String>,
    budget: usize,
}
pub(super) fn build<'a>(
    doc: &'a roxmltree::Document<'a>,
    lib: &'a [roxmltree::Document<'a>],
    pics: &'a HashMap<String, Pic>,
    fps: f32,
) -> Result<Vec<Stage>> {
    let root = doc.root_element();
    let Some(timelines) = child(root, "timelines") else {
        return Ok(vec![]);
    };
    let mut symbols = HashMap::new();
    for sym in lib {
        let x = sym.root_element();
        if let Some(name) = x.attribute("name")
            && let Some(t) = x.descendants().find(|n| n.has_tag_name("DOMTimeline"))
        {
            ensure!(
                symbols
                    .insert(animate::library_key(name).into_owned(), t)
                    .is_none(),
                "重名元件 {name}"
            );
        }
    }
    let w = num(root, "width", 550.);
    let h = num(root, "height", 400.);
    ensure!(
        (1.0..=16384.).contains(&w) && (1.0..=16384.).contains(&h),
        "舞台尺寸无效"
    );
    let mut out = vec![];
    let mut derived = 0;
    let mut budget = 65536;
    for t in timelines
        .children()
        .filter(|n| n.has_tag_name("DOMTimeline"))
    {
        ensure!(out.len() < 128, "场景过多");
        let title = t.attribute("name").unwrap_or("Animate").to_owned();
        let frames = extent(t);
        let mut scene = crate::editor::blank(&uid(), &title);
        scene["setup"]["camera"] = json!({"x":w/2.,"y":h/2.,"width":w,"height":h,"zoom":1});
        scene["script"] =
            json!([{"type":"action","id":uid(),"duration":frames as f32*1000./fps,"actions":[]}]);
        let mut b = Builder {
            symbols: &symbols,
            pics,
            indices: HashMap::new(),
            objects: vec![],
            stack: vec![],
            budget,
            stage: Stage {
                selected: true,
                title,
                fps,
                frames,
                width: w,
                height: h,
                scene,
                assets: Batch::default(),
                notes: BTreeSet::new(),
            },
        };
        if !b.stage.exportable() {
            b.warn("源尺寸或帧率超出视频导出范围，请保留工程设置");
        }
        if t.descendants()
            .any(|n| n.has_tag_name("Actionscript") || n.has_tag_name("script"))
        {
            b.warn("不导入脚本或交互跳转");
        }
        let mut setup = json!({"renderChain":[]});
        let mut bg = object("background", "舞台底色", w / 2., h / 2.);
        bg["color"] = json!(root.attribute("backgroundColor").unwrap_or("#ffffff"));
        bg["width"] = json!(w);
        bg["height"] = json!(h);
        b.attach(&mut setup, bg)?;
        b.timeline(t, &mut setup, &[])?;
        budget = b.budget;
        setup["objects"] = V::Array(b.objects);
        setup["camera"] = b.stage.scene["setup"]["camera"].take();
        b.stage.scene["setup"] = setup;
        derived += b.stage.assets.bytes;
        ensure!(derived <= 256 * MB, "转换后图片总量超限");
        out.push(b.stage);
    }
    Ok(out)
}
#[derive(Clone, Copy)]
struct Key<'a> {
    at: u32,
    end: u32,
    frame: Node<'a>,
    el: Node<'a>,
    matrix: Aff,
}
impl<'a> Builder<'a> {
    fn warn(&mut self, s: &str) {
        self.stage.notes.insert(s.to_owned());
    }
    fn spend(&mut self, n: usize) -> Result<()> {
        self.budget = self.budget.checked_sub(n).context("元件展开或关键帧超限")?;
        Ok(())
    }
    fn attach(&mut self, parent: &mut V, mut o: V) -> Result<()> {
        ensure!(self.objects.len() < LIMIT, "单场景最多展开 4096 个对象");
        if parent["id"].is_string() {
            o["parentId"] = parent["id"].clone();
            push(parent, "childIds", o["id"].clone());
        }
        o["zIndex"] = json!(arr(parent, "renderChain").len() + 1);
        push(parent, "renderChain", o["id"].clone());
        self.objects.push(o);
        Ok(())
    }
    fn resource(&mut self, id: &str, pic: Pic) -> Result<usize> {
        if let Some(&i) = self.indices.get(id) {
            return Ok(i);
        }
        let i = self.stage.assets.items.len();
        self.stage.assets.items.push(Item {
            name: id.into(),
            frames: vec![Frame {
                image: pic,
                ms: 100.,
            }],
            thumb: RgbaImage::new(0, 0),
            checked: true,
            layer: None,
            origin: "FLA/XFL".into(),
        });
        self.indices.insert(id.into(), i);
        Ok(i)
    }
    fn timeline(&mut self, t: Node<'a>, parent: &mut V, clock: &[V]) -> Result<()> {
        let total = extent(t);
        ensure!(total <= 100000, "时间轴过长");
        let layers = child(t, "layers")
            .context("时间轴没有图层")?
            .children()
            .filter(|x| x.has_tag_name("DOMLayer"))
            .collect::<Vec<_>>();
        self.spend(layers.len())?;
        let mut groups = vec![];
        for (i, l) in layers.iter().enumerate() {
            let typ = l.attribute("layerType").unwrap_or("");
            if typ == "guide" {
                groups.push(None);
                continue;
            }
            let first_child = self.objects.len();
            let mut layer = object("composite", l.attribute("name").unwrap_or("图层"), 0., 0.);
            layer["visible"] = json!(l.attribute("visible") != Some("false"));
            layer["aaXflLayer"] = json!(i);
            let mut runs: Vec<(usize, Vec<Key>)> = vec![];
            let mut last = BTreeMap::new();
            let mut prev_end = 0;
            for frame in child(*l, "frames")
                .into_iter()
                .flat_map(|v| v.children())
                .filter(|n| n.has_tag_name("DOMFrame"))
            {
                self.spend(1)?;
                let at = num(frame, "index", 0.) as u32;
                let end = at + num(frame, "duration", 1.).max(1.) as u32;
                ensure!(at >= prev_end, "图层的关键帧重叠或顺序异常");
                prev_end = end;
                if frame
                    .attribute("tweenType")
                    .is_some_and(|s| !matches!(s, "motion" | "none" | "shape" | "motion object"))
                {
                    self.warn("未知补间类型按关键帧保持");
                }
                if frame.has_attribute("soundName") {
                    self.warn("音轨未导入");
                }

                for (slot, el) in child(frame, "elements")
                    .into_iter()
                    .flat_map(|v| v.children())
                    .filter(|e| e.is_element())
                    .enumerate()
                {
                    self.spend(1)?;
                    let key = Key {
                        at,
                        end,
                        frame,
                        el,
                        matrix: matrix(el),
                    };
                    let tag = el.tag_name().name();
                    let signature = (
                        slot,
                        tag,
                        el.attribute("libraryItemName"),
                        el.attribute("name"),
                    );
                    let old: Option<usize> = last.get(&signature).copied();
                    if let Some(j) = old
                        && runs[j].1.last().unwrap().end == at
                        && (matches!(tag, "DOMBitmapInstance" | "DOMSymbolInstance")
                            || tag == "DOMShape"
                            || matches!(tag, "DOMRectangleObject" | "DOMOvalObject"))
                    {
                        runs[j].1.push(key);
                    } else {
                        last.insert(signature, runs.len());
                        runs.push((slot, vec![key]));
                    }
                }
            }
            runs.sort_by_key(|(slot, _)| *slot);
            for (_, run) in runs {
                self.instance(&run, total, &mut layer, clock, 0)?;
            }
            if typ == "mask" {
                let mut found = false;
                for mask in &mut self.objects[first_child..] {
                    if mask["type"] == "composite" {
                        continue;
                    }
                    if mask["type"] == "mask" {
                        self.stage
                            .notes
                            .insert("遮罩元件内部的二次裁切暂不叠加".into());
                        continue;
                    }
                    if mask["type"] == "text" {
                        self.stage.notes.insert("文字遮罩按文字边界矩形近似".into());
                    }
                    found = true;
                    mask["type"] = json!("mask");
                    mask["targetIds"] = json!([]);
                    mask["aaMaskGroup"] = layer["id"].clone();
                    if mask["shape"].is_null() {
                        mask["shape"] = json!("rect");
                    }
                }
                if !found {
                    self.warn("遮罩没有可用轮廓，对应内容未裁切");
                }
            }
            groups.push(Some(layer));
        }
        for (i, l) in layers.iter().enumerate() {
            if let Some(index) = l
                .attribute("parentLayerIndex")
                .and_then(|v| v.parse::<usize>().ok())
                && layers
                    .get(index)
                    .is_some_and(|v| v.attribute("layerType") == Some("mask"))
                && let (Some(mask), Some(target)) = (&groups[index], &groups[i])
            {
                for obj in self
                    .objects
                    .iter_mut()
                    .filter(|o| o["aaMaskGroup"] == mask["id"] && o["type"] == "mask")
                {
                    push(obj, "targetIds", target["id"].clone());
                }
            }
        }
        for i in (0..layers.len()).rev() {
            let Some(layer) = groups[i].take() else {
                continue;
            };
            if let Some(index) = layers[i]
                .attribute("parentLayerIndex")
                .and_then(|s| s.parse::<usize>().ok())
                && index < i
                && layers[index].attribute("layerType") == Some("folder")
                && let Some(folder) = &mut groups[index]
            {
                self.attach(folder, layer)?;
            } else {
                self.attach(parent, layer)?;
            }
        }
        Ok(())
    }
    fn instance(
        &mut self,
        keys: &[Key<'a>],
        total: u32,
        parent: &mut V,
        clock: &[V],
        depth: usize,
    ) -> Result<()> {
        ensure!(depth + self.stack.len() < 32, "嵌套超过 32 层");
        self.spend(1)?;
        let first = keys[0];
        let el = first.el;
        let id = animate::library_key(el.attribute("libraryItemName").unwrap_or(""));
        let id = id.as_ref();
        let name = el
            .attribute("name")
            .filter(|s| !s.is_empty())
            .unwrap_or(if id.is_empty() {
                el.tag_name().name()
            } else {
                id
            });
        let mut o = object("prop", name, 0., 0.);
        let mut center = [0., 0.];
        match el.tag_name().name() {
            "DOMBitmapInstance" => {
                let Some(pic) = self.pics.get(id) else {
                    self.warn("缺失位图，已跳过对应实例");
                    return Ok(());
                };
                let [w, h] = pic.size;
                o["width"] = json!(w);
                o["height"] = json!(h);
                center = [w as f32 / 2., h as f32 / 2.];
                o["aaStageBitmap"] = json!(self.resource(id, pic.clone())?);
            }
            "DOMSymbolInstance" => {
                ensure!(
                    !self.stack.iter().any(|s| s == id),
                    "循环元件 {} → {id}",
                    self.stack.join(" → ")
                );
                let Some(&timeline) = self.symbols.get(id) else {
                    self.warn("缺失元件，已跳过对应实例");
                    return Ok(());
                };
                o = object("composite", name, 0., 0.);
                o["aaSymbol"] = json!(id);
                o["aaSymbolFrames"] = json!(extent(timeline));
                let labels: Vec<_> = child(timeline, "layers")
                    .into_iter()
                    .flat_map(|v| v.children())
                    .filter_map(|l| child(l, "frames"))
                    .flat_map(|f| f.children())
                    .filter(|f| f.has_tag_name("DOMFrame"))
                    .filter_map(|f| {
                        let label = f.attribute("name")?.trim();
                        (!label.is_empty()).then(|| json!([num(f, "index", 0.) as u64 + 1, label]))
                    })
                    .collect();
                if !labels.is_empty() {
                    let mut by_frame = std::collections::BTreeMap::<String, Vec<_>>::new();
                    for item in labels {
                        by_frame
                            .entry(item[0].to_string())
                            .or_default()
                            .push(item[1].clone());
                    }
                    o["aaSymbolLabels"] = json!(by_frame);
                }
                let mut nested = clock.to_vec();
                let step = 1000. / self.stage.fps;
                nested.push(json!({"start":first.at as f32*step,"frame":step,"count":extent(timeline),"first":num(el,"firstFrame",0.),"mode":el.attribute("loop").unwrap_or("loop")}));
                self.stack.push(id.to_owned());
                self.timeline(timeline, &mut o, &nested)?;
                self.stack.pop();
            }
            "DOMGroup" => {
                o = object("composite", name, 0., 0.);
                for member in child(el, "members")
                    .into_iter()
                    .flat_map(|m| m.children())
                    .filter(|n| n.is_element())
                {
                    self.instance(
                        &[Key {
                            el: member,
                            matrix: group_member_matrix(member, first.matrix),
                            at: 0,
                            end: total,
                            ..first
                        }],
                        total,
                        &mut o,
                        clock,
                        depth + 1,
                    )?;
                }
            }
            "DOMStaticText" | "DOMDynamicText" | "DOMInputText" => {
                o = object("text", name, 0., 0.);
                o["content"] = json!(
                    el.descendants()
                        .filter(|t| t.has_tag_name("characters"))
                        .filter_map(|t| t.text())
                        .collect::<String>()
                );
                for k in ["width", "height"] {
                    o[k] = json!(num(el, k, 100.));
                }
                center = [
                    num(el, "left", 0.) + n(&o, "width", 0.) / 2.,
                    num(el, "top", 0.) + n(&o, "height", 0.) / 2.,
                ];
                if let Some(style) = el.descendants().find(|t| t.has_tag_name("DOMTextAttrs")) {
                    o["fontFamily"] = json!(style.attribute("face").unwrap_or("Microsoft YaHei"));
                    o["fontSize"] = json!(num(style, "size", 16.));
                    o["color"] = json!(style.attribute("fillColor").unwrap_or("#000000"));
                    o["strokeThickness"] = json!(0);
                }
                self.warn("文本采用首段字形样式和本机字体");
            }
            "DOMRectangleObject" | "DOMOvalObject"
                if keys.len() > 1
                    || el.descendants().any(|n| {
                        matches!(
                            n.tag_name().name(),
                            "LinearGradient" | "RadialGradient" | "BitmapFill" | "stroke"
                        )
                    }) =>
            {
                let Some(c) = self.vector(keys, &mut o)? else {
                    self.warn("无法解析的矢量图元已跳过");
                    return Ok(());
                };
                center = c;
            }
            "DOMRectangleObject" | "DOMOvalObject" => {
                let (w, h) = (
                    num(el, "objectWidth", num(el, "width", 1.)),
                    num(el, "objectHeight", num(el, "height", 1.)),
                );
                center = [num(el, "x", 0.) + w / 2., num(el, "y", 0.) + h / 2.];
                o["width"] = json!(w);
                o["height"] = json!(h);
                if el.has_tag_name("DOMOvalObject") {
                    o["shape"] = json!("ellipse");
                }
                if let Some(c) = el.descendants().find(|v| v.has_tag_name("SolidColor")) {
                    o["color"] = json!(c.attribute("color").unwrap_or("#000000"));
                    o["aaFillAlpha"] = json!(num(c, "alpha", 1.));
                } else {
                    o["color"] = json!("#000000");
                }
            }
            "DOMShape" => {
                let result = self.vector(keys, &mut o)?;
                let Some(c) = result else {
                    self.warn("未支持的矢量形状已跳过");
                    return Ok(());
                };
                center = c;
            }
            _ => {
                self.warn("跳过不支持的元素类型");
                return Ok(());
            }
        }
        if child(el, "matrix3D").is_some() {
            self.warn("3D 矩阵仅保留可用的二维部分");
        }
        if el
            .attribute("blendMode")
            .is_some_and(|k| !matches!(k, "normal" | "multiply" | "layer"))
        {
            self.warn("不支持的混合模式使用正常混合");
        }
        if el.attribute("blendMode") == Some("multiply") {
            o["blendMode"] = json!("multiply");
        }
        if let Some(color) = child(el, "color").and_then(|n| child(n, "Color"))
            && color.attributes().any(|a| !a.name().starts_with("alpha"))
        {
            self.warn("颜色变换仅保留透明度");
        }
        if child(el, "filters").is_some() {
            self.warn("部分滤镜未映射");
        }
        o["visible"] = json!(el.attribute("visible") != Some("false"));
        self.motion(&mut o, keys, total, center, clock)?;
        if o["aaFillAlpha"].is_number() {
            o["alpha"] = json!(n(&o, "alpha", 1.) * n(&o, "aaFillAlpha", 1.));
        }
        self.attach(parent, o)
    }
}
