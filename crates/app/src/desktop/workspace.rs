use super::{workspace_layout::*, *};
use DockSide::{Bottom, Left, Right, Top};
use PanelId::*;
use serde::{Deserialize, Serialize};
use std::io::Write;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Floating {
    panel: PanelId,
    rect: [f32; 4],
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Profile {
    name: String,
    #[serde(default)]
    aliases: std::collections::BTreeMap<String, String>,
    layout: WorkspaceLayout,
    floating: Vec<Floating>,
    hide_left: bool,
    hide_right: bool,
    hide_timeline: bool,
    script: bool,
    height: f32,
}
fn group(tabs: &[PanelId]) -> TabGroup {
    TabGroup {
        panels: tabs.to_vec(),
        active: tabs.first().copied(),
        ..Default::default()
    }
}

fn show_resizable_panel<R>(
    ui: &mut Ui,
    id: impl e::AsIdSalt,
    panel: e::Panel,
    preferred: &mut f32,
    axis: usize,
    min: f32,
    max: f32,
    contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let max = max.min(MAX_DOCK_SIZE);
    let min = min.min(max);
    let target = preferred.clamp(min, max);
    // Panel::show caches the displayed rectangle, including temporary viewport clamps.
    // Seed that cache from the workspace preference so the panel can grow back in place.
    let mut size = ui.available_size();
    size[axis] = target;
    let outer_rect = Rect::from_min_size(ui.available_rect_before_wrap().min, size);
    let panel_id = ui.scope_id().with(id);
    ui.data_mut(|data| data.insert_persisted(panel_id, e::panel::PanelState { outer_rect }));
    let out = panel
        .size_range(min..=max)
        .resizable(true)
        .show(ui, contents);
    let displayed = out.response.rect.size()[axis];
    // Bounded contents keep this difference attributable to a splitter resize.
    // Ignore rounding to the display pixel grid.
    if (displayed - target).abs() > 1. {
        *preferred = displayed.clamp(min, max);
    }
    out.inner
}
impl Profile {
    fn new(kind: WorkspaceKind) -> Self {
        let mut layout = WorkspaceLayout::preset(kind);
        let tabs = &mut layout.right.groups[0].panels;
        let left: &[PanelId] = match kind {
            WorkspaceKind::Animation => {
                tabs.extend([Script, Motion, Agent]);
                &[Project, Layers, Assets]
            }
            WorkspaceKind::Intelligent => &[Actors, Project, Layers, Properties, Assets],
            WorkspaceKind::VideoEditing => &[Project, Layers, Script, Agent],
            WorkspaceKind::AssetEditing => &[Assets, Project, Actors, Motion],
            WorkspaceKind::Effects => &[Layers, Project, Assets, Motion],
        };
        layout.left.groups.push(group(left));
        layout.right.size = INSPECTOR_DEFAULT;
        layout.tools_visible = kind != WorkspaceKind::VideoEditing;
        Self {
            name: kind.label().into(),
            aliases: Default::default(),
            layout,
            floating: vec![],
            hide_left: false,
            hide_right: false,
            hide_timeline: false,
            script: false,
            height: DEFAULT_BOTTOM_DOCK_SIZE,
        }
    }
    fn title(&self, p: PanelId) -> &str {
        self.aliases
            .get(p.id())
            .map(String::as_str)
            .unwrap_or(p.label())
    }
    fn rename(&mut self, p: PanelId, name: &str) {
        let name: String = name
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(12)
            .collect();
        if name.is_empty() || name == p.label() {
            self.aliases.remove(p.id());
        } else {
            self.aliases.insert(p.id().into(), name);
        }
    }
    fn locate(&self, p: PanelId) -> Option<(DockSide, usize)> {
        DockSide::ALL.into_iter().find_map(|s| {
            self.layout
                .dock(s)
                .groups
                .iter()
                .position(|g| g.panels.contains(&p))
                .map(|i| (s, i))
        })
    }
    fn visible(&self, p: PanelId) -> bool {
        self.floating.iter().any(|f| f.panel == p)
            || self.locate(p).is_some_and(|(s, i)| {
                !(s == Left && self.hide_left || s == Right && self.hide_right)
                    && self.layout.dock(s).groups[i].active_panel() == Some(p)
            })
    }
    fn reveal(&mut self, side: DockSide) {
        match side {
            Left => self.hide_left = false,
            Right => self.hide_right = false,
            _ => {}
        }
    }
    fn focus(&mut self, p: PanelId) {
        if self.floating.iter().any(|f| f.panel == p) {
            return;
        }
        if let Some((s, i)) = self.locate(p) {
            self.reveal(s);
            self.layout.dock_mut(s).groups[i].active = Some(p)
        } else {
            let s = Self::new(self.layout.kind).locate(p).map_or(Right, |x| x.0);
            self.place(p, s, 0, None);
        }
    }
    fn detach(&mut self, p: PanelId) {
        self.floating.retain(|f| f.panel != p);
        if let Some((s, i)) = self.locate(p) {
            self.layout.dock_mut(s).groups[i].panels.retain(|x| *x != p);
        }
    }
    fn place(&mut self, p: PanelId, s: DockSide, i: usize, before: Option<PanelId>) {
        if before == Some(p) {
            return;
        }
        self.detach(p);
        self.reveal(s);
        let groups = &mut self.layout.dock_mut(s).groups;
        if let Some(g) = groups.get_mut(i) {
            let index = before
                .and_then(|b| g.panels.iter().position(|x| *x == b))
                .unwrap_or(g.panels.len());
            g.panels.insert(index, p);
            g.active = Some(p);
        } else {
            groups.push(group(&[p]))
        }
        self.layout.normalize();
    }
    fn apply(&mut self, op: Move) {
        match op {
            Move::Place(p, s, i, b) => self.place(p, s, i, b),
            Move::Only(p) => {
                if let Some((s, i)) = self.locate(p) {
                    self.layout.dock_mut(s).groups[i] = group(&[p]);
                }
            }
            Move::Close(p) => self.detach(p),
            Move::Float(p, pos) => {
                self.detach(p);
                self.floating.push(Floating {
                    panel: p,
                    rect: [pos.x, pos.y, 330., 420.],
                });
            }
        }
        self.layout.normalize();
    }
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Preferences {
    version: u32,
    selected: usize,
    profiles: Vec<Profile>,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            version: 1,
            selected: 0,
            profiles: WorkspaceKind::ALL.into_iter().map(Profile::new).collect(),
        }
    }
}
impl Preferences {
    fn decode(bytes: &[u8]) -> Result<Self> {
        let mut prefs: Self = serde_json::from_slice(bytes)?;
        ensure!(
            prefs.version == 1
                && prefs.profiles.len() >= WorkspaceKind::ALL.len()
                && prefs.selected < prefs.profiles.len(),
            "工作区配置版本或索引错误"
        );
        for (i, p) in prefs.profiles.iter_mut().enumerate() {
            ensure!(
                p.layout.version == WORKSPACE_LAYOUT_VERSION
                    && WorkspaceKind::ALL
                        .get(i)
                        .is_none_or(|w| *w == p.layout.kind),
                "工作区布局版本不兼容"
            );
            p.height = p.height.clamp(TIMELINE_MIN, MAX_DOCK_SIZE);
            let mut seen = BTreeSet::new();
            p.floating.retain(|f| {
                seen.insert(f.panel)
                    && !DockSide::ALL.iter().any(|s| {
                        p.layout
                            .dock(*s)
                            .groups
                            .iter()
                            .any(|g| g.panels.contains(&f.panel))
                    })
            });
        }
        Ok(prefs)
    }
}
#[derive(Clone, Copy)]
enum Move {
    Place(PanelId, DockSide, usize, Option<PanelId>),
    Close(PanelId),
    Only(PanelId),
    Float(PanelId, Pos2),
}
#[derive(Default)]
pub(super) struct Workspace {
    prefs: Preferences,
    saved: Preferences,
    file: Option<PathBuf>,
    requests: Vec<PanelId>,
    pending: Option<Move>,
    generation: u64,
    motion_active: bool,
    name: String,
    pub(super) hand: bool,
    pub(super) grid: bool,
}
impl Workspace {
    pub(super) fn load(smoke: bool) -> Self {
        let mut ws = Self::default();
        if smoke {
            if let Ok(mode) = std::env::var("ANIMATION_AGENT_SMOKE")
                && let Some(kind) = (if mode == "cast" {
                    "workspace-intelligent"
                } else {
                    &mode
                })
                .strip_prefix("workspace-")
                .and_then(WorkspaceKind::from_id)
            {
                ws.prefs.selected = ws
                    .prefs
                    .profiles
                    .iter()
                    .position(|p| p.layout.kind == kind)
                    .unwrap_or_default();
            }
            return ws;
        }
        let dir = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("XDG_CONFIG_HOME"))
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
        if let Some(dir) = dir {
            let file = dir.join("AnimationAgent/workspaces-v1.json");
            match std::fs::read(&file) {
                Ok(bytes) => match Preferences::decode(&bytes) {
                    Ok(p) => {
                        ws.saved = p.clone();
                        ws.prefs = p
                    }
                    Err(_) => return ws,
                },
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => return ws,
                _ => {}
            }
            ws.file = Some(file);
        }
        ws
    }
    fn flush(&mut self) -> Result<()> {
        let Some(path) = &self.file else {
            return Ok(());
        };
        if self.saved == self.prefs {
            return Ok(());
        }
        let dir = path.parent().context("工作区目录无效")?;
        std::fs::create_dir_all(dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut temp, &self.prefs)?;
        temp.flush()?;
        temp.persist(path)?;
        self.saved = self.prefs.clone();
        Ok(())
    }
    fn profile(&self) -> &Profile {
        &self.prefs.profiles[self.prefs.selected]
    }
    fn current(&mut self) -> &mut Profile {
        &mut self.prefs.profiles[self.prefs.selected]
    }
    pub(super) fn request(&mut self, p: PanelId) {
        self.requests.push(p);
    }
    pub(super) fn visible(&self, p: PanelId) -> bool {
        self.profile().visible(p)
    }
    pub(super) fn update(&mut self) {
        if let Some(op) = self.pending.take() {
            self.current().apply(op);
        }
        for p in std::mem::take(&mut self.requests) {
            self.current().focus(p);
        }
    }
}
fn edge(side: DockSide) -> &'static str {
    match side {
        Left => "左侧",
        Right => "右侧",
        Top => "顶部",
        Bottom => "底部",
    }
}
fn tab_menu(ui: &mut Ui, p: PanelId, op: &mut Option<Move>, floating: bool) {
    for s in DockSide::ALL {
        if ui.button(format!("停靠到{}", edge(s))).clicked() {
            *op = Some(Move::Place(p, s, 0, None));
            ui.close();
        }
    }
    if !floating && ui.button("浮动窗口").clicked() {
        *op = Some(Move::Float(p, ui.cursor().min));
        ui.close();
    }
    if ui.button("关闭面板").clicked() {
        *op = Some(Move::Close(p));
        ui.close();
    }
}
impl Studio {
    pub(super) fn restore_layout(&mut self) {
        let p = self.workspace.profile();
        self.inspector_hidden = p.hide_right;
        self.timeline_script = p.script;
        self.workspace.generation += 1;
        self.workspace.hand = false;
        self.workspace.requests.clear();
        self.workspace.pending = None;
    }
    pub(super) fn save_layout(&mut self, ui: &Ui) {
        let p = self.workspace.current();
        p.hide_right = self.inspector_hidden;
        p.script = self.timeline_script;
        if !ui.input(|i| i.pointer.any_down())
            && let Err(err) = self.workspace.flush()
        {
            self.status = format!("无法保存工作区：{err}");
            self.workspace.file = None;
        }
    }
    fn workspace_menu(&mut self, ui: &mut Ui) {
        let mut switch = None;
        let selected = self.workspace.prefs.selected;
        for (i, p) in self.workspace.prefs.profiles.iter().enumerate() {
            if ui.selectable_label(selected == i, &p.name).clicked() {
                switch = Some(i);
                ui.close();
            }
        }
        ui.separator();
        ui.menu_button("另存工作区…", |ui| {
            ui.add(
                e::TextEdit::singleline(&mut self.workspace.name)
                    .align(e::Align2::LEFT_CENTER)
                    .margin(e::Margin::symmetric(8, 5))
                    .hint_text("工作区名称")
                    .char_limit(20)
                    .desired_width(160.),
            );
            let name = self.workspace.name.trim();
            if ui
                .add_enabled(
                    !name.is_empty()
                        && !self.workspace.prefs.profiles.iter().any(|p| p.name == name),
                    e::Button::new("保存为副本"),
                )
                .clicked()
            {
                let mut copy = self.workspace.profile().clone();
                copy.name = name.to_owned();
                switch = Some(self.workspace.prefs.profiles.len());
                self.workspace.prefs.profiles.push(copy);
                self.workspace.name.clear();
                ui.close();
            }
        });
        if ui.button("重置当前工作区").clicked() {
            let p = self.workspace.current();
            let name = p.name.clone();
            p.layout.reset();
            *p = Profile::new(p.layout.kind);
            p.name = name;
            switch = Some(selected);
            ui.close();
        }
        if selected >= WorkspaceKind::ALL.len() && ui.button("删除当前自定义工作区").clicked()
        {
            self.workspace.prefs.profiles.remove(selected);
            switch = Some(0);
            ui.close();
        }
        if let Some(i) = switch {
            self.workspace.prefs.selected = i;
            self.restore_layout();
        }
    }
    pub(super) fn window_menu(&mut self, ui: &mut Ui) {
        use super::menu::{check_item, mark, toggle};
        ui.menu_button((mark(false), "工作区"), |ui| self.workspace_menu(ui));
        ui.separator();
        toggle(
            ui,
            "工具栏",
            &mut self.workspace.current().layout.tools_visible,
        );
        for (label, hide) in [("折叠全部停靠栏", true), ("展开全部停靠栏", false)] {
            if ui.button((mark(false), label)).clicked() {
                let p = self.workspace.current();
                p.hide_left = hide;
                p.hide_timeline = hide;
                self.inspector_hidden = hide;
                ui.close();
            }
        }
        toggle(ui, "折叠左栏", &mut self.workspace.current().hide_left);
        toggle(ui, "折叠右栏", &mut self.inspector_hidden);
        toggle(
            ui,
            "折叠时间轴",
            &mut self.workspace.current().hide_timeline,
        );
        ui.separator();
        for p in PanelId::ALL {
            if check_item(ui, p.label(), self.workspace.visible(p)) {
                self.workspace.request(p);
                ui.close();
            }
        }
    }
    pub(super) fn hide_timeline(&mut self) {
        self.workspace.current().hide_timeline = true;
    }
    pub(super) fn workspace_selector(&mut self, ui: &mut Ui) {
        if ui.available_width() < 90. {
            return;
        }
        ui.with_layout(e::Layout::right_to_left(e::Align::Center), |ui| {
            if self.edit.preview.is_some()
                && !self.workspace.visible(Script)
                && ui.button("返回编排预览").clicked()
            {
                self.workspace.request(Script);
            }
            let name = &self.workspace.profile().name;
            let limit = ((ui.available_width() - 35.) / 15.).clamp(3., 12.) as usize;
            let mut label: String = name.chars().take(limit).collect();
            if label.len() < name.len() {
                label.push('…');
            }
            ui.menu_button(format!("{label}  ▾"), |ui| {
                ui.with_layout(e::Layout::top_down(e::Align::Min), |ui| {
                    self.workspace_menu(ui)
                });
            });
            if ui.available_width() > 55. {
                ui.weak("工作区");
            }
        });
    }
    pub(super) fn workspace_ui(&mut self, ui: &mut Ui) -> Result<()> {
        self.workspace.current().hide_right = self.inspector_hidden;
        self.workspace.update();
        self.inspector_hidden = self.workspace.profile().hide_right;
        if self.doc.scene().is_null() {
            self.workspace.current().focus(Project);
        }
        let stacks = [Top, Bottom]
            .into_iter()
            .filter(|s| !self.workspace.profile().layout.dock(*s).groups.is_empty())
            .count() as f32;
        let reserve = (ui.available_height() - PLAYER_MIN_HEIGHT - TIMELINE_MIN)
            .max(0.)
            .min(stacks * MIN_DOCK_SIZE);
        let id = self.workspace.generation;
        let motion_visible =
            self.workspace.visible(Motion) && crate::motion::draft_active(ui.ctx(), &self.doc);
        if motion_visible
            && !self.workspace.motion_active
            && !self.workspace.profile().hide_left
            && matches!(self.workspace.profile().locate(Layers), Some((Left, _)))
            && self.workspace.profile().locate(Layers) != self.workspace.profile().locate(Motion)
        {
            self.workspace.current().focus(Layers);
        }
        self.workspace.motion_active = motion_visible;
        if (!self.workspace.profile().hide_timeline || motion_visible)
            && !self.doc.scene().is_null()
        {
            let max = (ui.available_height() - PLAYER_MIN_HEIGHT - reserve).max(0.);
            let id = ("timeline", id);
            let mut height = self.workspace.profile().height;
            show_resizable_panel(
                ui,
                id,
                e::Panel::bottom(id).frame(appearance::frame(appearance::CHROME, 12, 6)),
                &mut height,
                1,
                TIMELINE_MIN,
                max,
                |ui| {
                    bounded_panel_content(ui, |ui| {
                        if motion_visible
                            && ui
                                .add_enabled_ui(!self.chat.busy(), |ui| {
                                    crate::motion::timeline(
                                        ui,
                                        &mut self.doc,
                                        &mut self.path_editor,
                                    )
                                })
                                .inner
                        {
                            return Ok(());
                        }
                        if !self.workspace.profile().hide_timeline {
                            self.timeline(ui)
                        } else {
                            Ok(())
                        }
                    })
                },
            )?;
            self.workspace.current().height = height;
        }
        if self.workspace.profile().layout.tools_visible {
            self.tool_column(ui)?;
        }
        for s in [Top, Bottom, Left, Right] {
            let p = self.workspace.profile();
            if (s == Left && p.hide_left)
                || (s == Right && self.inspector_hidden)
                || p.layout.dock(s).groups.is_empty()
            {
                continue;
            }
            let max = match s {
                Top if stacks > 1. => ui.available_height() - PLAYER_MIN_HEIGHT - MIN_DOCK_SIZE,
                Top | Bottom => ui.available_height() - PLAYER_MIN_HEIGHT,
                Left => {
                    ui.available_width()
                        - PLAYER_MIN_WIDTH
                        - if !self.inspector_hidden && !p.layout.right.groups.is_empty() {
                            INSPECTOR_MIN
                        } else {
                            0.
                        }
                }
                Right => ui.available_width() - PLAYER_MIN_WIDTH,
            };
            if max >= MIN_DOCK_SIZE {
                self.draw_dock(ui, s, max)?;
            } else if matches!(s, Top | Bottom) {
                // Do not rewrite the saved dock placement when the window is temporarily short.
                let tabs = p
                    .layout
                    .dock(s)
                    .groups
                    .iter()
                    .flat_map(|g| g.panels.clone())
                    .collect::<Vec<_>>();
                e::Panel::top(("folded", s)).exact_size(26.).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.weak(edge(s));
                        for p in tabs {
                            if ui
                                .button(p.label())
                                .on_hover_text("可用空间不足，点击浮动显示")
                                .clicked()
                            {
                                self.workspace.pending = Some(Move::Float(p, ui.cursor().min));
                            }
                        }
                    });
                });
            }
        }
        self.draw_floating(ui)?;
        self.drop_edges(ui);
        Ok(())
    }
    pub(super) fn draw_dock(&mut self, ui: &mut Ui, s: DockSide, max: f32) -> Result<()> {
        let id = ("workspace-dock", self.workspace.generation, s);
        let panel = match s {
            Left => e::Panel::left(id),
            Right => e::Panel::right(id),
            Top => e::Panel::top(id),
            Bottom => e::Panel::bottom(id),
        };
        let min = match s {
            Left => LIBRARY_MIN,
            Right => INSPECTOR_MIN,
            _ => MIN_DOCK_SIZE,
        };
        let mut size = self.workspace.profile().layout.dock(s).size;
        show_resizable_panel(
            ui,
            id,
            panel.frame(appearance::frame(appearance::SURFACE, 8, 6)),
            &mut size,
            if matches!(s, Left | Right) { 0 } else { 1 },
            min,
            max,
            |ui| bounded_panel_content(ui, |ui| self.draw_groups(ui, s)),
        )?;
        self.workspace.current().layout.dock_mut(s).size = size;
        Ok(())
    }
    fn draw_groups(&mut self, ui: &mut Ui, s: DockSide) -> Result<()> {
        let groups = self.workspace.profile().layout.dock(s).groups.clone();
        let vertical = matches!(s, Left | Right);
        let bounds = ui.available_rect_before_wrap();
        let length = if vertical {
            bounds.height()
        } else {
            bounds.width()
        };
        let sum = groups.iter().map(|g| g.share).sum::<f32>();
        let mut offset = 0.;
        for (i, g) in groups.iter().enumerate() {
            let extent = length * g.share / sum;
            let mut area = bounds;
            if vertical {
                area.min.y += offset;
                area.max.y = area.min.y + extent;
            } else {
                area.min.x += offset;
                area.max.x = area.min.x + extent;
            }
            offset += extent;
            if i > 0 {
                let mut bar = area;
                if vertical {
                    bar.max.y = bar.min.y + 4.;
                    area.min.y += 4.;
                } else {
                    bar.max.x = bar.min.x + 4.;
                    area.min.x += 4.;
                }
                let r = ui
                    .interact(bar, ui.scope_id().with(("split", i)), Sense::drag())
                    .on_hover_cursor(if vertical {
                        e::CursorIcon::ResizeVertical
                    } else {
                        e::CursorIcon::ResizeHorizontal
                    });
                ui.painter().rect_filled(
                    bar,
                    0.,
                    if r.hovered() || r.dragged() {
                        appearance::ACCENT
                    } else {
                        appearance::LINE
                    },
                );
                if r.dragged() {
                    let delta = if vertical {
                        r.drag_delta().y
                    } else {
                        r.drag_delta().x
                    } * sum
                        / length.max(1.);
                    let a = groups[i - 1].share;
                    let b = g.share;
                    let min = (100. * sum / length.max(1.))
                        .min((a + b) * 0.5)
                        .max(MIN_GROUP_SHARE);
                    let next = (a + delta).clamp(min, (a + b - min).max(min));
                    let items = &mut self.workspace.current().layout.dock_mut(s).groups;
                    items[i - 1].share = next;
                    items[i].share = a + b - next;
                }
            }
            if !area.is_positive() {
                continue;
            }
            let mut sub = ui.new_child(e::UiBuilder::new().max_rect(area).id_salt(("stack", i)));
            sub.shrink_clip_rect(area);
            self.draw_tabs(&mut sub, s, i, g)?;
        }
        Ok(())
    }
    fn tab_picker(&self, ui: &mut Ui, s: DockSide, i: usize, g: &TabGroup, op: &mut Option<Move>) {
        ui.weak("添加或移入本组");
        for q in PanelId::ALL {
            if !g.panels.contains(&q)
                && ui
                    .button(self.workspace.profile().title(q))
                    .on_hover_text(q.label())
                    .clicked()
            {
                *op = Some(Move::Place(q, s, i, None));
                ui.close();
            }
        }
    }
    fn tab_options(
        &mut self,
        ui: &mut Ui,
        p: PanelId,
        s: DockSide,
        i: usize,
        g: &TabGroup,
        op: &mut Option<Move>,
    ) {
        ui.menu_button("添加或移入标签页", |ui| {
            self.tab_picker(ui, s, i, g, op)
        });
        ui.menu_button("重命名标签页", |ui| {
            let id = ui.make_persistent_id(("rename", self.workspace.generation, p));
            let mut name = ui
                .data(|d| d.get_temp::<String>(id))
                .unwrap_or_else(|| self.workspace.profile().title(p).to_owned());
            ui.weak(format!("{} · 仅当前工作区", p.label()));
            let r = ui.add(
                e::TextEdit::singleline(&mut name)
                    .align(e::Align2::LEFT_CENTER)
                    .margin(e::Margin::symmetric(8, 5))
                    .char_limit(12)
                    .desired_width(145.),
            );
            let apply = r.lost_focus() && ui.input(|k| k.key_pressed(e::Key::Enter))
                || ui.button("确定").clicked();
            let reset = ui.button("恢复默认名称").clicked();
            if apply || reset {
                self.workspace
                    .current()
                    .rename(p, if reset { "" } else { &name });
                ui.data_mut(|d| d.remove::<String>(id));
                ui.close();
            } else {
                ui.data_mut(|d| d.insert_temp(id, name));
            }
        });
        if g.panels.len() > 1 && ui.button("关闭组内其他标签页").clicked() {
            *op = Some(Move::Only(p));
            ui.close();
        }
        ui.separator();
        tab_menu(ui, p, op, false);
    }
    fn draw_tabs(&mut self, ui: &mut Ui, s: DockSide, i: usize, g: &TabGroup) -> Result<()> {
        let Some(mut active) = g.active_panel() else {
            return Ok(());
        };
        let mut op = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.;
            let plus = ui.available_width() > 240.;
            let width = (ui.available_width()
                - if s == Left { 56. } else { 30. }
                - if plus { 28. } else { 0. })
            .max(1.);
            let strip = ui.allocate_ui_with_layout(
                vec2(width, 26.),
                e::Layout::left_to_right(e::Align::Center),
                |ui| {
                    ui.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));
                    e::ScrollArea::horizontal()
                        .scroll_bar_visibility(e::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .id_salt("tabs")
                        .max_width(width)
                        .show(ui, |ui| {
                            ui.spacing_mut().button_padding = vec2(5., 4.);
                            for &p in &g.panels {
                                let r = ui
                                    .add(
                                        e::Button::selectable(
                                            active == p,
                                            self.workspace.profile().title(p),
                                        )
                                        .sense(Sense::click_and_drag()),
                                    )
                                    .on_hover_text("拖动调整位置 · 右键停靠或浮动");
                                if r.clicked() {
                                    active = p;
                                }
                                if p == active
                                    && (r.rect.left() < ui.clip_rect().left() - 1.
                                        || r.rect.right() > ui.clip_rect().right() + 1.)
                                    && !ui.input(|i| i.pointer.any_down())
                                {
                                    r.scroll_to_me(None);
                                }
                                r.dnd_set_drag_payload(p);
                                if r.dnd_hover_payload::<PanelId>().is_some() {
                                    ui.painter().vline(
                                        r.rect.left(),
                                        r.rect.y_range(),
                                        Stroke::new(2., appearance::ACCENT),
                                    );
                                }
                                if let Some(source) = r.dnd_release_payload::<PanelId>() {
                                    op = Some(Move::Place(*source, s, i, Some(p)));
                                }
                                r.context_menu(|ui| {
                                    if g.panels.len() > 1 && ui.button("拆分为新标签组").clicked()
                                    {
                                        op = Some(Move::Place(p, s, usize::MAX, None));
                                        ui.close();
                                    }
                                    self.tab_options(ui, p, s, i, g, &mut op);
                                });
                            }
                        });
                },
            );
            if let Some(source) = strip.response.dnd_release_payload::<PanelId>() {
                op = Some(Move::Place(*source, s, i, None));
            }
            if plus {
                ui.menu_button("＋", |ui| self.tab_picker(ui, s, i, g, &mut op))
                    .response
                    .on_hover_text("添加或移入标签页");
            }
            ui.menu_button("⋯", |ui| {
                for &p in &g.panels {
                    if ui
                        .selectable_label(active == p, self.workspace.profile().title(p))
                        .clicked()
                    {
                        active = p;
                        ui.close();
                    }
                }
                ui.separator();
                self.tab_options(ui, active, s, i, g, &mut op);
            });
            if s == Left {
                ui.add_space((ui.available_width() - 24.).max(0.));
            }
            if s == Left
                && ui
                    .add(e::Button::new("×").frame(false))
                    .on_hover_text("收起左栏 · 从窗口菜单恢复")
                    .clicked()
            {
                self.workspace.current().hide_left = true;
            }
        });
        self.workspace.current().layout.dock_mut(s).groups[i].active = Some(active);
        if op.is_some() {
            self.workspace.pending = op;
            ui.ctx().request_repaint();
        }
        ui.separator();
        ui.push_id(active.id(), |ui| self.panel_content(ui, active))
            .inner
    }
    fn panel_content(&mut self, ui: &mut Ui, p: PanelId) -> Result<()> {
        if let Some(error) = self.edit.errors.get(&p) {
            ui.colored_label(C::LIGHT_RED, format!("{} · 操作失败", p.label()));
            ui.label(error);
            if ui.button("复制详情").clicked() {
                ui.ctx().copy_text(error.clone());
            }
            if ui.button("重新打开面板").clicked() {
                self.edit.errors.remove(&p);
            }
            return Ok(());
        }
        if let Err(e) = self.panel_body(ui, p) {
            self.edit.errors.insert(p, format!("{e:#}"));
            ui.ctx().request_repaint();
        }
        Ok(())
    }
    fn panel_body(&mut self, ui: &mut Ui, p: PanelId) -> Result<()> {
        if p != Agent && self.chat.busy() {
            ui.disable();
        }
        if p != Project && p != Agent && self.doc.scene().is_null() {
            ui.weak("请先新增场景");
            return Ok(());
        }
        match p {
            Agent | Script | Properties | Parameters | Motion => self.inspector_content(ui, p),
            Layers => self.layers(ui),
            _ => {
                e::ScrollArea::vertical()
                    .id_salt(p.id())
                    .show(ui, |ui| -> Result<()> {
                        match p {
                            Project => self.project(ui)?,
                            Assets => {
                                self.models.image_button(ui, &self.doc);
                                self.assets(ui)?;
                            }
                            Character => crate::library::model_panel(ui, &mut self.doc),
                            Actors => {
                                if ui.button("人物模型工作台 ↗").clicked() {
                                    self.workspace.request(Character);
                                }
                                if crate::library::actors(ui, &mut self.doc, &mut self.models)? {
                                    self.setup = true;
                                    self.workspace.request(Properties);
                                }
                            }
                            Voice => {
                                ui.heading("场景配音");
                                self.models
                                    .controls(ui, &mut self.endpoint, &mut self.voice);
                                self.models.audio_button(ui, &self.doc);
                                if self.models.can_speak(&self.doc, None)
                                    && ui.button("本场配音加入队列").clicked()
                                {
                                    self.synth(true)?;
                                }
                                if ui.button("编辑台词与单句配音").clicked() {
                                    self.workspace.request(Script);
                                }
                            }
                            Library => {
                                if ui.button("编辑源素材…").clicked() {
                                    self.pick_source(false)?;
                                }
                                ui.weak("点击模板在当前场景中创建实例");
                                for (key, title) in [
                                    ("compositeCharacters", "人物模型"),
                                    ("sceneTemplates", "场景模板"),
                                ] {
                                    ui.separator();
                                    ui.strong(title);
                                    if arr(&self.doc.p, key).is_empty() {
                                        ui.weak("暂无模板");
                                    }
                                    let mut add = None;
                                    for (i, t) in arr(&self.doc.p, key).iter().enumerate() {
                                        if ui.button(format!("＋ {}", st(t, "name"))).clicked() {
                                            add = Some(i)
                                        }
                                    }
                                    if let Some(i) = add {
                                        let t = self.doc.p[key][i].clone();
                                        self.doc.instantiate(&t);
                                        self.setup = true;
                                        self.workspace.request(Properties);
                                    }
                                }
                                if ui.button("打开素材管理").clicked() {
                                    self.workspace.request(Assets);
                                }
                            }
                            Effects => self.plugin_menu(ui)?,
                            _ => unreachable!(),
                        }
                        Ok(())
                    })
                    .inner
            }
        }
    }
    fn draw_floating(&mut self, ui: &mut Ui) -> Result<()> {
        for (index, f) in self.workspace.profile().floating.clone().iter().enumerate() {
            let mut open = true;
            let p = f.panel;
            let [x, y, w, h] = f.rect;
            let bounds = ui.ctx().content_rect();
            let mut op = None;
            let win = e::Window::new(self.workspace.profile().title(p).to_owned())
                .id(e::Id::unique(("floating", self.workspace.generation, p)))
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_pos(pos2(
                    x.clamp(bounds.left(), (bounds.right() - 160.).max(bounds.left())),
                    y.clamp(bounds.top(), (bounds.bottom() - 100.).max(bounds.top())),
                ))
                .default_size(vec2(w.clamp(220., 1200.), h.clamp(140., 1000.)))
                .constrain_to(bounds)
                .show(ui.ctx(), |ui| {
                    if !ui.is_enabled() {
                        return Ok(());
                    }
                    bounded_panel_content(ui, |ui| {
                        if self.worker.is_some() || self.importing.is_some() {
                            ui.disable();
                        }
                        ui.horizontal(|ui| {
                            ui.add(e::Label::new("拖回停靠区").sense(Sense::drag()))
                                .dnd_set_drag_payload(p);
                            ui.menu_button("停靠", |ui| tab_menu(ui, p, &mut op, true));
                        });
                        ui.separator();
                        let result = self.panel_content(ui, p);
                        result
                    })
                });
            if let Some(r) = win {
                if let Some(result) = r.inner {
                    result?;
                }
                let rect = r.response.rect;
                self.workspace.current().floating[index].rect =
                    [rect.left(), rect.top(), rect.width(), rect.height()];
            }
            if !open {
                op = Some(Move::Close(p));
            }
            if op.is_some() {
                self.workspace.pending = op;
                ui.ctx().request_repaint();
            }
        }
        Ok(())
    }
    fn drop_edges(&mut self, ui: &mut Ui) {
        let Some(p) = e::DragAndDrop::payload::<PanelId>(ui.ctx()) else {
            return;
        };
        let area = ui.available_rect_before_wrap();
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let paint = ui.ctx().layer_painter(e::LayerId::new(
            e::Order::Tooltip,
            e::Id::unique("dock-hints"),
        ));
        for (s, center) in [
            (Left, area.left_center() + vec2(42., 0.)),
            (Right, area.right_center() - vec2(42., 0.)),
            (Top, area.center_top() + vec2(0., 24.)),
            (Bottom, area.center_bottom() - vec2(0., 24.)),
        ] {
            let r = Rect::from_center_size(center, vec2(74., 32.));
            let hover = pointer.is_some_and(|pt| r.contains(pt));
            paint.rect_filled(
                r,
                4.,
                if hover {
                    appearance::ACCENT
                } else {
                    appearance::CHROME
                },
            );
            paint.text(
                center,
                e::Align2::CENTER_CENTER,
                edge(s),
                e::FontId::proportional(13.),
                if hover { INK } else { C::WHITE },
            );
            if hover && ui.input(|i| i.pointer.any_released()) {
                self.workspace.pending = Some(Move::Place(*p, s, 0, None));
                ui.ctx().request_repaint();
                return;
            }
        }
        if let Some(pt) = pointer.filter(|pt| area.contains(*pt)) {
            paint.text(
                pt + vec2(12., 10.),
                e::Align2::LEFT_TOP,
                format!("浮动 · {}", p.label()),
                e::FontId::proportional(14.),
                appearance::ACCENT,
            );
            if ui.input(|i| i.pointer.any_released()) {
                self.workspace.pending = Some(Move::Float(*p, pt));
                ui.ctx().request_repaint();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tab_move_split_float_and_reopen_keep_one_owner() {
        let mut p = Profile::new(WorkspaceKind::Animation);
        p.apply(Move::Place(Agent, Left, 0, Some(Layers)));
        assert_eq!(
            p.layout.left.groups[0].panels,
            [Project, Agent, Layers, Assets]
        );
        assert!(p.visible(Agent));
        p.apply(Move::Place(Agent, Left, usize::MAX, None));
        assert_eq!(p.locate(Agent), Some((Left, 1)));
        p.apply(Move::Float(Agent, pos2(100., 120.)));
        assert!(p.locate(Agent).is_none());
        assert_eq!(p.layout.left.groups.len(), 1);
        p.apply(Move::Place(Agent, Bottom, 0, None));
        assert!(p.floating.is_empty());
        assert_eq!(p.locate(Agent), Some((Bottom, 0)));
        p.apply(Move::Close(Agent));
        assert!(!p.visible(Agent));
        p.focus(Agent);
        assert!(p.visible(Agent));
    }
    #[test]
    fn custom_tab_settings_are_local_and_backward_compatible() {
        let mut p = Profile::new(WorkspaceKind::Animation);
        let mut old = serde_json::to_value(&p).unwrap();
        old.as_object_mut().unwrap().remove("aliases");
        let old: Profile = serde_json::from_value(old).unwrap();
        p.apply(Move::Place(Character, Left, 0, Some(Layers)));
        p.rename(Character, "  模型编辑  ");
        p.apply(Move::Only(Character));
        assert_eq!(p.layout.left.groups[0].panels, [Character]);
        assert_eq!(p.title(Character), "模型编辑");
        assert_eq!(old.title(Character), Character.label());
        p.focus(Layers);
        assert!(p.visible(Layers));
        p.rename(Character, "");
        assert_eq!(p.title(Character), Character.label());
    }
    #[test]
    fn custom_layout_round_trip_and_future_version_guard() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("layout.json");
        let mut ws = Workspace {
            file: Some(file.clone()),
            ..Default::default()
        };
        let mut copy = ws.profile().clone();
        copy.name = "自定义布局".into();
        copy.rename(Layers, "部件");
        copy.apply(Move::Float(Layers, pos2(50., 80.)));
        ws.prefs.profiles.push(copy);
        ws.prefs.selected = 5;
        ws.flush()?;
        let p = Preferences::decode(&std::fs::read(&file)?)?;
        assert!(p == ws.prefs);
        assert!(p.profiles[0].floating.is_empty());
        ws.prefs.selected = 2;
        ws.flush()?;
        let mut json = serde_json::to_value(&ws.prefs)?;
        json["version"] = json!(99);
        assert!(Preferences::decode(&serde_json::to_vec(&json)?).is_err());
        assert!(Preferences::decode(b"broken").is_err());
        Ok(())
    }
    #[test]
    fn dpi_clamp_preserves_and_restores_preferred_splitter_size() {
        let ctx = e::Context::default();
        let mut preferred = 320.;
        for (pixels_per_point, width, max, expected) in [
            (1., 1300., 500., 320.),
            (1.5, 1000., 200., 200.),
            (1.5, 1000., 200., 200.),
            (1.25, 1200., 400., 320.),
        ] {
            let mut input = e::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 620.))),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&e::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(pixels_per_point);
            ctx.run_ui(input, |ui| {
                let available = ui.available_width();
                show_resizable_panel(
                    ui,
                    "dpi-test-dock",
                    e::Panel::right("dpi-test-dock"),
                    &mut preferred,
                    0,
                    MIN_DOCK_SIZE,
                    max,
                    |ui| ui.take_available_space(),
                );
                let displayed = available - ui.available_width();
                assert!(
                    (displayed - expected).abs() <= 1.,
                    "{displayed} vs {expected}"
                );
                assert_eq!(preferred, 320.);
            })
            .drop_without_applying_deltas();
        }
    }
    #[test]
    fn presets_draw_at_minimum_size_and_keep_scene_state() -> Result<()> {
        let mut app = Studio {
            doc: Document::open(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../examples/stage.aaproj")
                    .as_path(),
            )?,
            time: 600.,
            ..Default::default()
        };
        app.chat.init();
        let key = app.doc.path.clone();
        let ctx = e::Context::default();
        appearance::install(&ctx);
        for i in 0..5 {
            app.workspace.prefs.selected = i;
            app.restore_layout();
            for width in [1000., 1360.] {
                let input = e::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 554.))),
                    ..Default::default()
                };
                ctx.run_ui(input, |ui| {
                    app.workspace_ui(ui).unwrap();
                    assert!(ui.available_width() >= PLAYER_MIN_WIDTH - 2.);
                    assert!(ui.available_height() >= PLAYER_MIN_HEIGHT - 2.);
                })
                .drop_without_applying_deltas();
            }
            assert_eq!(app.time, 600.);
            assert_eq!(app.doc.path, key);
        }
        Ok(())
    }
    #[test]
    fn audit_tabs_keep_stage_width_on_repeated_pointer_motion() -> Result<()> {
        let mut app = Studio {
            doc: Document::open(
                &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/stage.aaproj"),
            )?,
            ..Default::default()
        };
        app.chat.init();
        app.restore_layout();
        let ctx = e::Context::default();
        appearance::install(&ctx);
        for p in [
            Project, Assets, Actors, Layers, Motion, Script, Agent, Properties,
        ] {
            app.workspace.request(p);
            let mut last = None;
            for frame in 0..18 {
                let input = e::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 554.))),
                    events: vec![e::Event::PointerMoved(pos2(
                        710. + (frame * 15) as f32,
                        140.,
                    ))],
                    ..Default::default()
                };
                ctx.run_ui(input, |ui| {
                    app.workspace_ui(ui).unwrap();
                    let width = ui.available_width();
                    assert!(width >= PLAYER_MIN_WIDTH - 2., "{p:?} {width}");
                    if frame > 10
                        && let Some(old) = last
                    {
                        assert!(width >= old - 1., "{p:?} keeps expanding {old} -> {width}");
                    }
                    last = Some(width);
                })
                .drop_without_applying_deltas();
            }
            assert!(app.edit.errors.is_empty(), "{:?}", app.edit.errors);
        }
        Ok(())
    }
}
