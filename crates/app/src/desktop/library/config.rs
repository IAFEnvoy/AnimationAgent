use super::*;
use crate::document::object;
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
};

pub(super) struct Import {
    name: String,
    nodes: V,
    paths: BTreeMap<String, PathBuf>,
    pub missing: Vec<String>,
}

fn walk(dir: &Path, base: &Path, files: &mut Vec<(String, PathBuf)>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            walk(&path, base, files)?;
        } else if kind.is_file()
            && path
                .extension()
                .is_some_and(|ext| image_ext(&ext.to_string_lossy()))
        {
            files.push((
                path.strip_prefix(base)?
                    .to_string_lossy()
                    .replace('\\', "/")
                    .to_lowercase(),
                path,
            ));
        }
    }
    Ok(())
}

fn image_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp"
    )
}

fn normalized(raw: &str) -> String {
    let raw = raw.strip_prefix("file:///").unwrap_or(raw);
    let mut bytes = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        if raw.as_bytes()[i] == b'%'
            && let Some(hex) = raw.get(i + 1..i + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            bytes.push(byte);
            i += 3;
        } else {
            bytes.push(raw.as_bytes()[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&bytes)
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_lowercase()
}

fn collect<'a>(node: &'a V, paths: &mut Vec<&'a str>) -> Result<()> {
    match st(node, "type") {
        "composite" => {
            for child in node["children"]
                .as_array()
                .context("组合缺少 children 数组")?
            {
                collect(child, paths)?;
            }
        }
        "symbol" => {
            let transform = &node["instanceTransform"];
            for (part, keys) in [
                (
                    transform,
                    &["width", "height", "scaleX", "scaleY", "rotation"][..],
                ),
                (
                    &transform["registrationPoint"],
                    &["parentX", "parentY", "localX", "localY"][..],
                ),
            ] {
                ensure!(
                    keys.iter()
                        .all(|key| part[key].as_f64().is_some_and(|v| (v as f32).is_finite())),
                    "元件「{}」变换数据不完整",
                    st(node, "name")
                );
            }
            let frames = node["frames"].as_array().context("元件缺少 frames 数组")?;
            for frame in frames {
                let path = st(frame, "path");
                ensure!(
                    !path.is_empty() && frame["keyframe"].as_u64().is_some(),
                    "无效帧路径或关键帧编号"
                );
                paths.push(path);
            }
        }
        kind => anyhow::bail!("不支持的配置节点：{kind}"),
    }
    Ok(())
}

fn upgrade(v: &mut V) -> Result<()> {
    ensure!(v.is_object(), "旧版节点不是对象");
    if !v["children"].is_array()
        && let Some(key) = ["parts", "layers"]
            .into_iter()
            .find(|key| v[*key].is_array())
    {
        v["children"] = v[key].take();
    }
    if let Some(children) = v["children"].as_array_mut() {
        for child in children {
            upgrade(child)?
        }
        v["type"] = json!("composite");
        return Ok(());
    }
    ensure!(
        v["frames"].is_array() || v["path"].is_string(),
        "不支持的旧版节点，请检查图层与帧路径"
    );
    v["type"] = json!("symbol");
    if !v["frames"].is_array() {
        v["frames"] = json!([v["path"]]);
    }
    for (i, f) in v["frames"].as_array_mut().unwrap().iter_mut().enumerate() {
        if f.is_string() {
            *f = json!({"path":f});
        }
        ensure!(f.is_object(), "无效旧版帧");
        if f["keyframe"].is_null() {
            f["keyframe"] = json!(i)
        }
    }
    if v["instanceTransform"]["registrationPoint"].is_null() {
        let t = &v["instanceTransform"];
        ensure!(t.is_null() || t.is_object(), "无效旧版分件变换");
        let number = |key: &str| t[key].as_f64().or_else(|| v[key].as_f64());
        let dimension = |key: &str| {
            number(key)
                .or_else(|| v["bounds"][key].as_f64())
                .unwrap_or_default()
        };
        let (w, h) = (dimension("width"), dimension("height"));
        ensure!(w > 0. && h > 0., "旧版分件缺少宽高");
        let local = |axis: &str, size: f64| {
            v["trimOffset"][axis]
                .as_f64()
                .map_or(size / 2., |offset| -offset)
        };
        v["instanceTransform"] = json!({
            "width": w, "height": h,
            "scaleX": number("scaleX").unwrap_or(1.),
            "scaleY": number("scaleY").unwrap_or(1.),
            "rotation": number("rotation").unwrap_or_default(),
            "registrationPoint": {
                "parentX": number("x").unwrap_or_default(),
                "parentY": number("y").unwrap_or_default(),
                "localX": local("x", w),
                "localY": local("y", h)
            }
        });
    }
    Ok(())
}
impl Import {
    pub(super) fn read(config: &Path, base: &Path) -> Result<Self> {
        let mut nodes: V =
            serde_json::from_str(fs::read_to_string(config)?.trim_start_matches('\u{feff}'))?;
        let version: Option<Vec<u32>> = st(&nodes, "version")
            .strip_prefix("ver")
            .and_then(|v| v.split('.').map(|s| s.parse().ok()).collect());
        let major = match version.as_deref() {
            Some([major, _, _]) if *major > 0 => *major,
            // Early flat exports can be recognized by their character and parts fields.
            _ if nodes.get("version").is_none()
                && nodes["character"].is_string()
                && nodes["parts"].is_array() =>
            {
                1
            }
            _ => anyhow::bail!("无法识别人物配置版本"),
        };
        if major == 1 {
            if !nodes["name"].is_string() && nodes["character"].is_string() {
                nodes["name"] = nodes["character"].clone();
            }
            upgrade(&mut nodes)?;
        }
        ensure!(nodes["type"] == "composite", "配置根必须是 composite");
        let mut required = vec![];
        collect(&nodes, &mut required)?;
        required.sort_unstable();
        required.dedup();
        let mut files = Vec::new();
        walk(base, base, &mut files)?;
        let mut paths = BTreeMap::new();
        let mut missing = Vec::new();
        for raw in required {
            let literal = raw.replace('\\', "/").to_lowercase();
            let key = normalized(raw);
            let mut candidates = files
                .iter()
                .filter(|(relative, _)| {
                    literal == *relative
                        || key == *relative
                        || key
                            .strip_suffix(relative.as_str())
                            .is_some_and(|p| p.ends_with('/'))
                })
                .collect::<Vec<_>>();
            let rank = |name: &str| (literal == name, key == name, name.len());
            candidates.sort_unstable_by_key(|(name, _)| std::cmp::Reverse(rank(name)));
            match candidates.as_slice() {
                [first, second, ..] if rank(&first.0) == rank(&second.0) => {
                    missing.push(format!("路径歧义：{raw}"))
                }
                [(_, path), ..] if image::image_dimensions(path).is_ok() => {
                    paths.insert(raw.into(), path.clone());
                }
                [..] => missing.push(format!("缺失或无法读取：{raw}")),
            }
        }
        let name = st(&nodes, "name").trim();
        Ok(Self {
            name: if name.is_empty() {
                "导入人物".into()
            } else {
                name.into()
            },
            nodes,
            paths,
            missing,
        })
    }

    pub(super) fn template(&self, mut import: impl FnMut(&Path) -> Result<String>) -> Result<V> {
        ensure!(self.missing.is_empty(), "请补齐资源后重新扫描");
        let mut urls = HashMap::new();
        let mut by_path = HashMap::new();
        for (raw, path) in &self.paths {
            let url = match by_path.entry(path) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => e.insert(import(path)?),
            };
            urls.insert(raw.as_str(), url.as_str().to_owned());
        }
        let mut objects = convert(&self.nodes, &urls);
        let root = objects[0]["id"].clone();
        objects[0]["x"] = json!(0);
        objects[0]["y"] = json!(0);
        Ok(
            json!({"id":uid(),"name":self.name,"gender":"other","tags":[],"createdAt":now(),"rootCompositeId":root,"renderChain":[root],"objects":objects}),
        )
    }
}

fn convert(node: &V, urls: &HashMap<&str, String>) -> Vec<V> {
    let kind = st(node, "type");
    let name = st(node, "name");
    let mut out = object(kind, name, 0., 0.);
    out["alpha"] = json!(n(node, "alpha", 1.).clamp(0., 1.));
    if kind == "symbol" {
        let t = &node["instanceTransform"];
        let r = &t["registrationPoint"];
        for (axis, dimension, parent, local) in [
            ("x", "width", "parentX", "localX"),
            ("y", "height", "parentY", "localY"),
        ] {
            out[dimension] = t[dimension].clone();
            out[axis] = json!(n(r, parent, 0.) + n(t, dimension, 0.) / 2. - n(r, local, 0.));
        }
        for field in ["scaleX", "scaleY"] {
            out[field] = t[field].clone();
        }
        out["rotation"] = json!(n(t, "rotation", 0.).to_radians());
        let mut groups = BTreeMap::<u64, Vec<&V>>::new();
        for f in arr(node, "frames") {
            groups
                .entry(f["keyframe"].as_u64().unwrap())
                .or_default()
                .push(f);
        }
        for (index, mut frames) in groups {
            frames.sort_by_key(|f| f["subIndex"].as_u64().unwrap_or_default());
            let label = frames
                .iter()
                .find_map(|f| f["label"].as_str().filter(|s| !s.is_empty()))
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{name} 帧 {}", index.saturating_add(1)));
            let id = uid();
            let frame_url = |f: &V| &urls[st(f, "path")];
            let material = if frames.len() == 1 {
                json!({"id":id,"name":label,"type":"static","url":frame_url(frames[0])})
            } else {
                let frames = frames
                    .into_iter()
                    .map(|f| json!({"id":uid(),"url":frame_url(f)}))
                    .collect::<Vec<_>>();
                json!({"id":id,"name":label,"type":"animation","frames":frames,"fps":24,"loop":true})
            };
            if out["currentMaterialId"].is_null() {
                out["currentMaterialId"] = json!(id);
            }
            push(&mut out, "materials", material);
        }
        return vec![out];
    }
    let mut branches = arr(node, "children")
        .iter()
        .map(|c| convert(c, urls))
        .collect::<Vec<_>>();
    let bounds = |axis, size, scale| {
        branches
            .iter()
            .map(|b| {
                let o = &b[0];
                let center = n(o, axis, 0.);
                let half = n(o, size, 0.).abs() * n(o, scale, 1.).abs() / 2.;
                (center - half, center + half)
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
            .unwrap_or_default()
    };
    let (left, right) = bounds("x", "width", "scaleX");
    let (top, bottom) = bounds("y", "height", "scaleY");
    let (x, y) = ((left + right) / 2., (top + bottom) / 2.);
    out["x"] = json!(x);
    out["y"] = json!(y);
    out["width"] = json!(right - left);
    out["height"] = json!(bottom - top);
    out["compositeLocked"] = json!(true);
    for branch in &mut branches {
        let child = &mut branch[0];
        child["x"] = json!(n(child, "x", 0.) - x);
        child["y"] = json!(n(child, "y", 0.) - y);
        child["parentId"] = out["id"].clone();
        for key in ["childIds", "renderChain"] {
            push(&mut out, key, child["id"].clone());
        }
    }
    std::iter::once(out)
        .chain(branches.into_iter().flatten())
        .collect()
}

#[test]
fn config_nested_frames_and_missing_resources() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("config.json");
    let pixel = image::RgbaImage::new(1, 1);
    pixel.save(dir.path().join("A.png"))?;
    let mut config = json!({"version":"ver2.0.0","type":"composite","name":"人物","children":[{"type":"composite","children":[{"type":"symbol","name":"头","instanceTransform":{"width":10,"height":20,"scaleX":1,"scaleY":1,"rotation":90,"registrationPoint":{"parentX":4,"parentY":5,"localX":5,"localY":10}},"frames":[{"keyframe":0,"subIndex":1,"path":"b.png"},{"keyframe":0,"subIndex":0,"path":"file:///x/a.png"}]}]}]});
    fs::write(&path, config.to_string())?;
    let report = Import::read(&path, dir.path())?;
    assert_eq!(report.missing.len(), 1);
    assert!(
        report
            .template(|_| panic!("must not copy incomplete import"))
            .is_err()
    );
    pixel.save(dir.path().join("b.png"))?;
    let t = Import::read(&path, dir.path())?
        .template(|p| Ok(p.file_name().unwrap().to_string_lossy().into_owned()))?;
    assert_eq!(t["objects"][0]["renderChain"][0], t["objects"][1]["id"]);
    assert_eq!(t["objects"][2]["parentId"], t["objects"][1]["id"]);
    assert_eq!(t["objects"][2]["materials"][0]["frames"][0]["url"], "A.png");
    config["version"] = json!("ver1.9.9");
    fs::write(&path, config.to_string())?;
    assert!(Import::read(&path, dir.path())?.missing.is_empty());
    fs::write(
        &path,
        json!({"version":"ver1.0.0","layers":[{"width":20,"height":30,"path":"b.png"}]})
            .to_string(),
    )?;
    assert!(Import::read(&path, dir.path())?.missing.is_empty());
    Ok(())
}

#[test]
fn legacy_flat_character_preserves_registration_and_frame_order() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("config.json");
    let pixel = image::RgbaImage::new(1, 1);
    for name in ["face happy.png", "face%20happy.png"] {
        pixel.save(dir.path().join(name))?;
    }
    let mut config = json!({
        "character": "旧人物",
        "exportLevel": 2,
        "parts": [
            {
                "name": "表情",
                "instanceTransform": {"x":100,"y":50,"scaleX":-1,"rotation":90},
                "bounds": {"width":40,"height":20},
                "trimOffset": {"x":-6,"y":-3},
                "frames": [
                    {"path":"face%20happy.png","keyframe":0,"subIndex":1},
                    {"path":"file:///D:/export/face%20happy.png","keyframe":0,"subIndex":0}
                ]
            },
            {"name":"身体","width":40,"height":20,"path":"face%20happy.png"}
        ]
    });
    for version in [None, Some("ver1.0.0")] {
        if let Some(version) = version {
            config["version"] = json!(version);
        }
        fs::write(&path, config.to_string())?;
        let mut copies = 0;
        let t = Import::read(&path, dir.path())?.template(|p| {
            copies += 1;
            Ok(p.file_name().unwrap().to_string_lossy().into_owned())
        })?;
        assert_eq!(copies, 2);
        assert_eq!(t["name"], "旧人物");
        let root = &t["objects"][0];
        let face = &t["objects"][1];
        let body = &t["objects"][2];
        assert_eq!(root["renderChain"], json!([face["id"], body["id"]]));
        assert_eq!(face["parentId"], root["id"]);
        assert_eq!(face["x"], 57.);
        assert_eq!(face["y"], 28.5);
        assert_eq!(body["x"], -57.);
        assert_eq!(face["scaleX"], -1.);
        assert!((face["rotation"].as_f64().unwrap() - std::f64::consts::FRAC_PI_2).abs() < 1e-6);
        let frames = &face["materials"][0]["frames"];
        assert_eq!(frames[0]["url"], "face happy.png");
        assert_eq!(frames[1]["url"], "face%20happy.png");
        assert_eq!(body["materials"][0]["url"], "face%20happy.png");
    }
    config["version"] = json!("unknown");
    fs::write(&path, config.to_string())?;
    assert!(Import::read(&path, dir.path()).is_err());
    Ok(())
}
