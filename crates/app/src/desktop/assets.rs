use super::*;
impl Studio {
    pub(super) fn assets(&mut self, ui: &mut Ui) -> Result<()> {
        ui.horizontal_wrapped(|ui| {
            for (i, k) in ["道具", "背景", "表情"].iter().enumerate() {
                ui.selectable_value(&mut self.source, i, *k);
            }
        });
        if button(ui, "导入动画 / 分层素材")
            && let Some(paths) = rfd::FileDialog::new()
                .add_filter(
                    "素材包与动画",
                    &[
                        "zip", "fla", "xfl", "xml", "swf", "psd", "png", "apng", "gif", "webp",
                        "jpg", "jpeg",
                    ],
                )
                .pick_files()
        {
            self.begin_import(paths, false);
        }
        if ui.button("导入 PNG 序列").clicked()
            && let Some(paths) = rfd::FileDialog::new()
                .add_filter("PNG 多选", &["png"])
                .pick_files()
        {
            self.begin_import(paths, true);
        }
        if ui.button("导入 XFL 目录").clicked()
            && let Some(path) = rfd::FileDialog::new().pick_folder()
        {
            self.begin_import(vec![path], false);
        }
        if button(ui, "导入图片 / 音频")
            && let Some(paths) = rfd::FileDialog::new()
                .add_filter(
                    "媒体",
                    &[
                        "png", "jpg", "jpeg", "webp", "gif", "apng", "mp3", "wav", "flac", "ogg",
                        "m4a",
                    ],
                )
                .pick_files()
        {
            let mut imports = vec![];
            for path in paths {
                if import::advanced(&path) {
                    imports.push(path);
                    continue;
                }
                self.doc
                    .import(&path, ["prop", "background", "expression"][self.source])?;
            }
            if !imports.is_empty() {
                self.begin_import(imports, false);
            }
            self.setup = true;
            self.right = 0;
        }
        ui.weak("也可把文件拖入窗口");
        crate::library::actors(ui, &mut self.doc);
        ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("搜索名称或标签"));
        let query = self.filter.trim().to_lowercase();
        ui.separator();
        for (field, label, kind) in [
            ("props", "道具", "prop"),
            ("backgrounds", "背景", "background"),
            ("expressions", "表情", "expression"),
            ("sounds", "音频", "audio"),
            ("compositeCharacters", "人物", "character"),
            ("sceneTemplates", "场景模板", "template"),
        ] {
            let assets: Vec<V> = match field {
                "expressions" => self.doc.p["expressions"]
                    .as_object()
                    .into_iter()
                    .flat_map(|a| a.values().cloned())
                    .collect(),
                "compositeCharacters" | "sceneTemplates" => arr(&self.doc.p, field).to_vec(),
                _ => arr(&self.doc.p["assets"], field).to_vec(),
            };
            ui.collapsing(format!("{}   {}",label,assets.len()),|ui|{
                for a in assets{
                    if !st(&a,"name").to_lowercase().contains(&query)&&!a["tags"].to_string().to_lowercase().contains(&query){continue}
                    ui.push_id(st(&a,"id"),|ui|ui.horizontal(|ui|{
                        let name=st(&a,"name");
                        if ui.button(format!("＋ {name}")).clicked(){
                            if matches!(kind,"character"|"template"){self.doc.instantiate(&a)}
                            else{let mut o=self.doc.make(kind,name);o["refId"]=a["id"].clone();if kind=="background"{o["width"]=json!(1456);o["height"]=json!(819);}crate::project::imports::fit(&mut o,&a);self.doc.insert(o);}
                            self.setup=true;self.right=0;
                        }
                        if kind=="character"&&ui.small_button("建演员").clicked(){crate::library::add_actor(&mut self.doc.p,&a);}
                        if ui.small_button("移除").on_hover_text("仅移除未使用的条目，保留磁盘文件").clicked()&&let Err(e)=crate::library::remove(&mut self.doc.p,field,st(&a,"id")){self.status=e.to_string();}
                        if kind=="audio"&&ui.small_button("设为配乐").clicked(){
                            let ep=&mut self.doc.p["episodes"][self.doc.ep];let end=arr(ep,"scenes").len()-1;
                            let track=json!({"id":uid(),"assetId":a["id"],"start":{"sceneId":ep["scenes"][0]["id"],"blockId":null},"end":{"sceneId":ep["scenes"][end]["id"],"blockId":null},"volume":0.5,"loop":true});
                            push(ep,"bgmTracks",track);
                        }
                    }));
                }
            });
        }
        ui.separator();
        ui.horizontal_wrapped(|ui|{
            for(k,label)in[("sceneTemplates","存为模板"),("compositeCharacters","存为人物")]{
                if ui.button(label).clicked(){
                    let s=self.doc.scene();let data=if k=="compositeCharacters"{
                        match crate::library::character_template(s,&self.doc.object){Ok(v)=>v,Err(e)=>{self.status=e.to_string();continue}}
                    }else{json!({"id":uid(),"name":s["title"],"gender":"other","createdAt":now(),"tags":[],"objects":s["setup"]["objects"],"renderChain":s["setup"]["renderChain"]})};
                    push(&mut self.doc.p,k,data);
                }
            }
        });
        let assets = &self.doc.p["assets"];
        let sounds = arr(assets, "sounds")
            .iter()
            .chain(arr(assets, "musics"))
            .map(|v| (st(v, "id").to_string(), st(v, "name").to_string()))
            .collect::<Vec<_>>();
        let ep = &mut self.doc.p["episodes"][self.doc.ep];
        let bounds = arr(ep, "scenes")
            .iter()
            .map(|s| {
                (
                    st(s, "id").to_owned(),
                    st(s, "title").to_owned(),
                    arr(s, "script")
                        .iter()
                        .enumerate()
                        .map(|(i, b)| {
                            (
                                st(b, "id").to_owned(),
                                format!(
                                    "{} {}",
                                    i + 1,
                                    st(b, "text").chars().take(10).collect::<String>()
                                ),
                            )
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>();
        if let Some(tracks) = ep.get_mut("bgmTracks").and_then(V::as_array_mut) {
            let mut remove = None;
            for (i, t) in tracks.iter_mut().enumerate() {
                ui.push_id(i, |ui| {
                    ui.collapsing(format!("配乐 {}", i + 1), |ui| {
                        let pairs = sounds
                            .iter()
                            .map(|(a, b)| (a.as_str(), b.as_str()))
                            .collect::<Vec<_>>();
                        inspector::choice(ui, t, "assetId", "音频", &pairs);
                        inspector::num(ui, t, "volume", "音量", 1., 0., 1., 0.01);
                        inspector::check(ui, t, "loop", "循环", false);
                        for (key, label) in [("fadeIn", "淡入 秒"), ("fadeOut", "淡出 秒")] {
                            inspector::num(ui, t, key, label, 0., 0., 300., 0.1);
                        }
                        for (key, label) in [("start", "开始"), ("end", "结束")] {
                            ui.push_id(key, |ui| {
                                let m = &mut t[key];
                                let before = m["sceneId"].clone();
                                let scenes = bounds
                                    .iter()
                                    .map(|(id, title, _)| (id.as_str(), title.as_str()))
                                    .collect::<Vec<_>>();
                                inspector::choice(ui, m, "sceneId", label, &scenes);
                                if before != m["sceneId"] {
                                    m["blockId"] = V::Null;
                                }
                                if let Some((_, _, blocks)) =
                                    bounds.iter().find(|(id, _, _)| m["sceneId"] == *id)
                                {
                                    let opts = blocks
                                        .iter()
                                        .map(|(id, text)| (id.as_str(), text.as_str()))
                                        .collect::<Vec<_>>();
                                    inspector::choice(ui, m, "blockId", "剧本段", &opts);
                                    if ui.small_button(format!("使用场景{label}")).clicked() {
                                        m["blockId"] = V::Null;
                                    }
                                }
                            });
                        }
                        if ui.button("移除配乐").clicked() {
                            remove = Some(i);
                        }
                    });
                });
            }
            if let Some(i) = remove {
                tracks.remove(i);
            }
        }
        Ok(())
    }
}
