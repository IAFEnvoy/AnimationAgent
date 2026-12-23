use super::transport::{frame_index, last_frame_time, timecode};
use super::*;
#[derive(Default)]
pub(super) struct Range {
    pub start: Option<u64>,
    pub end: Option<u64>,
    pub enabled: bool,
    scene: String,
}
#[derive(Default)]
pub(super) struct Tools {
    pub range: Range,
    pub jump_open: bool,
    jump: String,
    focus: bool,
    pub diagnostics: String,
    report: String,
    scan: Option<(PathBuf, mpsc::Receiver<String>)>,
    show: bool,
    source: PathBuf,
}
fn fps(p: &V) -> f32 {
    n(&p["meta"], "fps", 25.).clamp(1., 120.)
}
impl Range {
    pub(super) fn bounds(&self, rate: f32, duration: f32) -> Option<(f32, f32)> {
        let (a, b) = (self.start?, self.end?);
        let start = a as f32 * 1000. / rate;
        let end = ((b as f32 + 1.) * 1000. / rate).min(duration);
        (a <= b && end > start && b <= frame_index(last_frame_time(duration, rate), rate))
            .then_some((start, end))
    }
}
impl Studio {
    pub(super) fn sync_range(&mut self) {
        let r = &mut self.tools.range;
        let scene = st(self.doc.scene(), "id");
        if r.scene != scene {
            let was_looping = r.enabled;
            self.tools.reset_scene();
            self.tools.range.scene = scene.into();
            if was_looping {
                self.stop();
            }
        }
        if self.tools.range.enabled && self.region().is_none() {
            self.stop();
            self.tools.range.enabled = false;
            self.status = "区间已超出场景，请重新标记".into();
        }
    }
    pub(super) fn region(&self) -> Option<(f32, f32)> {
        let r = &self.tools.range;
        if !r.enabled {
            return None;
        }
        r.bounds(fps(&self.doc.p), length(self.doc.scene()))
    }
    pub(super) fn open_jump(&mut self) {
        self.stop();
        self.tools.jump_open = true;
        self.tools.focus = true;
        self.tools.jump = frame_index(self.time, fps(&self.doc.p)).to_string();
    }
    pub(super) fn jump_window(&mut self, ui: &Ui, rate: f32) {
        if !self.tools.jump_open {
            return;
        }
        let last = frame_index(last_frame_time(length(self.doc.scene()), rate), rate);
        let mut open = true;
        let mut close = false;
        e::Window::new("跳转到帧")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(e::Align2::CENTER_CENTER, [0., 0.])
            .show(ui.ctx(), |ui| {
                ui.set_width(260.);
                ui.label(format!("当前场景 · 0 – {last} 帧 · {rate} fps"));
                let response = ui.text_edit_singleline(&mut self.tools.jump);
                if std::mem::take(&mut self.tools.focus) {
                    response.request_focus();
                }
                let target = self
                    .tools
                    .jump
                    .trim()
                    .parse::<u64>()
                    .ok()
                    .filter(|v| *v <= last);
                if target.is_none() {
                    ui.colored_label(C::LIGHT_RED, "请输入范围内的整数帧号");
                }
                ui.horizontal(|ui| {
                    if (ui
                        .add_enabled(target.is_some(), e::Button::new("跳转"))
                        .clicked()
                        || ui.input(|i| i.key_pressed(e::Key::Enter)))
                        && let Some(index) = target
                    {
                        self.stop();
                        self.setup = false;
                        self.time = index as f32 * 1000. / rate;
                        close = true;
                    }
                    close |=
                        ui.button("取消").clicked() || ui.input(|i| i.key_pressed(e::Key::Escape));
                });
            });
        self.tools.jump_open = open && !close;
    }
    fn mark(&mut self, first: bool) {
        self.sync_range();
        self.stop();
        let rate = fps(&self.doc.p);
        let index = frame_index(
            self.time
                .min(last_frame_time(length(self.doc.scene()), rate)),
            rate,
        );
        let r = &mut self.tools.range;
        if first {
            r.start = Some(index);
            if r.end.is_some_and(|e| e < index) {
                r.end = None;
            }
        } else {
            r.end = Some(index);
            if r.start.is_some_and(|a| a > index) {
                r.start = None;
            }
        }
        r.enabled = r.bounds(rate, length(self.doc.scene())).is_some();
        if r.enabled {
            self.player.looping = false;
        }
        self.status = format!(
            "已设置{} · 第 {index} 帧{}",
            if first { "入点" } else { "出点" },
            if r.enabled {
                " · 区间循环已开启"
            } else {
                ""
            }
        );
    }
    pub(super) fn range_keys(&mut self, ui: &Ui) {
        if self.doc.scene().is_null() || self.path_editor.is_some() {
            return;
        }
        if self.keymap.hit(ui, commands::Action::In) {
            self.mark(true);
        } else if self.keymap.hit(ui, commands::Action::Out) {
            self.mark(false);
        }
    }
    pub(super) fn range_menu(&mut self, ui: &mut Ui) {
        if ui.button((menu::mark(false), "跳转到帧…")).clicked() {
            self.open_jump();
            ui.close();
        }
        for (first, label, point) in [
            (true, "设置入点", self.tools.range.start),
            (false, "设置出点", self.tools.range.end),
        ] {
            let text = point.map_or_else(|| label.into(), |n| format!("{label}   ·   {n} 帧"));
            let action = if first {
                commands::Action::In
            } else {
                commands::Action::Out
            };
            if ui
                .add(
                    e::Button::new((menu::mark(false), text))
                        .shortcut_text(self.keymap.label(ui.ctx(), action)),
                )
                .clicked()
            {
                self.mark(first);
                ui.close();
            }
        }
        let valid = self
            .tools
            .range
            .bounds(fps(&self.doc.p), length(self.doc.scene()))
            .is_some();
        if ui
            .add_enabled_ui(valid, |ui| {
                menu::check_item(ui, "区间循环（含出点）", self.tools.range.enabled)
            })
            .inner
        {
            self.stop();
            self.tools.range.enabled ^= true;
            self.player.looping = false;
        }
        if ui.button((menu::mark(false), "清除入点和出点")).clicked() {
            self.stop();
            self.tools.reset_scene();
            ui.close();
        }
        ui.separator();
    }
}
pub(super) fn references(doc: &Document, ms: f32) -> Vec<(&'static str, String)> {
    let scene = doc.scene();
    let mut rows = vec![];
    if scene.is_null() {
        return rows;
    }
    let rate = fps(&doc.p);
    let id = st(scene, "id");
    rows.push((
        "当前场景",
        format!("@场景{}", json!({"id":id,"title":scene["title"]})),
    ));
    rows.push((
        "播放位置",
        format!(
            "@位置[场景 {id} · {} · 第 {} 帧（从0开始）· {ms:.2} ms]",
            timecode(ms, rate),
            frame_index(ms, rate)
        ),
    ));
    if let Some(i) = doc.selected() {
        let o = &doc.objs()[i];
        rows.push((
            "选中对象",
            format!("@对象{}", json!({"scene":id,"id":o["id"],"name":o["name"]})),
        ));
        let actor = st(&o["extraInfo"], "actorId");
        if !actor.is_empty()
            && let Some(a) = arr(&doc.p, "actors").iter().find(|a| a["id"] == actor)
        {
            rows.push((
                "关联人物",
                format!("@人物{}", json!({"id":actor,"name":a["name"]})),
            ));
        }
    }
    rows
}
fn report(p: &V, path: &Path) -> Result<String> {
    let root = path.parent().context("无法定位素材目录")?;
    let scenes = arr(p, "episodes")
        .iter()
        .flat_map(|ep| arr(ep, "scenes"))
        .collect::<Vec<_>>();
    let objects: usize = scenes
        .iter()
        .map(|s| arr(&s["setup"], "objects").len())
        .sum();
    let lines = scenes
        .iter()
        .flat_map(|s| arr(s, "script"))
        .filter(|b| b["type"] == "dialogue")
        .count();
    let ms: f32 = scenes.iter().map(|s| length(s)).sum();
    let old = if crate::package::native(path) {
        crate::package::index(path)?
    } else {
        Default::default()
    };
    let refs = crate::package::refs(p, Some(root), &old)?;
    let mut issues = Vec::new();
    let mut bytes = 0u64;
    for file in &refs {
        match crate::render::resolve(root, file).and_then(|path| crate::package::fingerprint(&path))
        {
            Ok(value) => {
                bytes += value["size"].as_u64().unwrap_or(0);
                if old.get(file).is_some_and(|v| v != &value) {
                    issues.push(format!("内容变更 · {file}"));
                }
            }
            Err(_) => issues.push(format!("缺失或不可读 · {file}")),
        }
    }
    Ok(format!(
        "{}  ·  {} × {}  ·  {} fps\n{} 集   /   {} 场   /   {:.2} 秒\n{} 位人物   /   {objects} 个场景对象   /   {lines} 条对白\n{} 个素材引用   ·   {:.2} MiB\n\n{}",
        st(&p["meta"], "name"),
        n(&p["meta"], "w", 1920.),
        n(&p["meta"], "h", 1080.),
        fps(p),
        arr(p, "episodes").len(),
        scenes.len(),
        ms / 1000.,
        arr(p, "actors").len(),
        refs.len(),
        bytes as f64 / 1048576.,
        if issues.is_empty() {
            "未发现素材异常".into()
        } else {
            format!("发现 {} 项异常\n{}", issues.len(), issues.join("\n"))
        }
    ))
}
impl Tools {
    pub fn reset_scene(&mut self) {
        self.range = Range::default();
        self.jump_open = false;
    }
    pub fn scan(&mut self, doc: &Document) {
        self.source = doc.path.clone();
        self.show = true;
        if self.scan.is_some() {
            return;
        }
        let p = doc.p.clone();
        let path = doc.path.clone();
        let (tx, rx) = mpsc::channel();
        self.scan = Some((path.clone(), rx));
        self.report.clear();
        std::thread::spawn(move || {
            let _ = tx.send(report(&p, &path).unwrap_or_else(|e| format!("检查失败：{e:#}")));
        });
    }
    pub fn windows(&mut self, ctx: &e::Context, path: &Path) {
        if let Some((source, rx)) = &self.scan {
            if source != path {
                self.scan = None;
                self.show = false;
                return;
            }
            match rx.try_recv() {
                Ok(text) => {
                    self.report = text;
                    self.scan = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(120))
                }
                Err(_) => {
                    self.scan = None;
                    self.report = "检查中断".into();
                }
            }
        }
        if self.source != path {
            self.show = false;
        }
        if !self.show {
            return;
        }
        e::Window::new("工程统计与素材检查")
            .open(&mut self.show)
            .default_width(420.)
            .show(ctx, |ui| {
                if self.scan.is_some() {
                    ui.spinner();
                    ui.label("正在读取素材并核对文件指纹…");
                    return;
                }
                e::ScrollArea::vertical().max_height(320.).show(ui, |ui| {
                    ui.add(e::Label::new(&self.report).wrap());
                });
                ui.separator();
                if ui.button("复制检查结果").clicked() {
                    ctx.copy_text(self.report.clone());
                }
            });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inclusive_out() {
        let mut r = Range {
            start: Some(2),
            end: Some(4),
            ..Default::default()
        };
        assert_eq!(r.bounds(25., 1000.), Some((80., 200.)));
        assert_eq!(r.bounds(25., 190.), Some((80., 190.)));
        r.end = Some(1);
        assert!(r.bounds(25., 1000.).is_none());
    }
    #[test]
    fn no_private_actor_data() {
        let mut doc = Document::default();
        doc.p = json!({"actors":[{"id":"a","voice":"secret"}],"episodes":[{"scenes":[{"id":"s","setup":{"objects":[{"id":"o","extraInfo":{"actorId":"a"}}]}}]}]});
        doc.object = "o".into();
        let refs = references(&doc, 400.);
        assert_eq!(refs.len(), 4);
        assert!(!format!("{refs:?}").contains("secret"));
    }
    #[test]
    fn missing_media() {
        let dir = tempfile::tempdir().unwrap();
        let p = json!({"assets":[{"url":"lost.png"},{"url":"lost.png"}]});
        let text = report(&p, &dir.path().join("test.anime")).unwrap();
        assert_eq!(text.matches("lost.png").count(), 1);
    }
}
