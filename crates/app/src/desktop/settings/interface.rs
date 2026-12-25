use super::*;
use std::path::PathBuf;

#[derive(serde::Serialize, serde::Deserialize, PartialEq, Clone)]
pub(super) struct Options {
    scale: u16,
    delay: u16,
    still: bool,
    mascot: bool,
    motion: f32,
    #[serde(default)]
    autosave: Autosave,
}
#[derive(serde::Serialize, serde::Deserialize, PartialEq, Clone, Copy)]
struct Autosave {
    #[serde(default)]
    enabled: bool,
    idle_ms: u64,
    keep: usize,
}
impl Default for Autosave {
    fn default() -> Self {
        Self {
            enabled: false,
            idle_ms: 450,
            keep: 5,
        }
    }
}
impl Preferences {
    pub(in crate::desktop) fn auto_write(&self) -> bool {
        self.options.as_ref().is_some_and(|o| o.autosave.enabled)
    }
    pub(in crate::desktop) fn autosave_delay(&self) -> Duration {
        Duration::from_millis(
            self.options
                .as_ref()
                .map(|o| o.autosave)
                .unwrap_or_default()
                .idle_ms,
        )
    }
}
impl Options {
    fn path() -> anyhow::Result<PathBuf> {
        Ok(PathBuf::from(
            std::env::var_os("LOCALAPPDATA").ok_or_else(|| anyhow::anyhow!("找不到用户目录"))?,
        )
        .join("AnimationAgent/interface.json"))
    }
    fn save(&self) -> anyhow::Result<()> {
        let path = Self::path()?;
        let dir = path.parent().unwrap();
        std::fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut file, self)?;
        file.persist(path)?;
        Ok(())
    }
    fn apply(&self, ctx: &e::Context, notices: &mut notices::Notices) {
        ctx.set_zoom_factor(self.scale as f32 / 100.);
        ctx.global_style_mut(|style| {
            style.interaction.tooltip_delay = self.delay as f32 / 1000.;
            style.interaction.show_tooltips_only_when_still = self.still;
            style.animation_time = self.motion;
        });
        if notices.mascot != self.mascot {
            notices.toggle(ctx);
        }
    }
}
impl Studio {
    pub(super) fn init_options(&mut self, ctx: &e::Context) {
        if self.preferences.options.is_some() {
            return;
        }
        self.notices.init(ctx);
        let style = ctx.global_style();
        let mut options = Options {
            scale: (ctx.zoom_factor() * 100.).round() as u16,
            delay: (style.interaction.tooltip_delay * 1000.) as u16,
            still: style.interaction.show_tooltips_only_when_still,
            mascot: self.notices.mascot,
            motion: style.animation_time,
            autosave: Autosave::default(),
        };
        let read = || -> anyhow::Result<Option<Options>> {
            let path = Options::path()?;
            if !path.try_exists()? {
                return Ok(None);
            }
            let mut o: Options = serde_json::from_slice(&std::fs::read(path)?)?;
            anyhow::ensure!(
                (80..=150).contains(&o.scale) && o.delay <= 2000 && (0.0..=1.0).contains(&o.motion),
                "界面参数超出范围"
            );
            o.autosave.idle_ms = o.autosave.idle_ms.clamp(450, 60000);
            o.autosave.keep = o.autosave.keep.clamp(1, 50);
            Ok(Some(o))
        };
        match read() {
            Ok(Some(o)) => {
                o.apply(ctx, &mut self.notices);
                options = o;
            }
            Ok(None) => {}
            Err(err) => self.preferences.warning = format!("界面配置加载失败：{err}"),
        }
        self.recovery.set_saved_limit(options.autosave.keep);
        self.preferences.options = Some(options);
    }
    pub(super) fn interface_page(&mut self, ui: &mut Ui, page: Page, h: f32, close: &mut bool) {
        let prefs = &mut self.preferences;
        let o = prefs.options.as_mut().unwrap();
        let before = o.clone();
        e::ScrollArea::vertical().max_height(h).show(ui, |ui| {
            if !prefs.warning.is_empty() {
                ui.colored_label(e::Color32::LIGHT_RED, &prefs.warning);
            }
            match page {
                Page::General => {
                    if page.section(&prefs.filter, 0) {
                        ui.strong("通知与错误提示");
                        ui.checkbox(&mut o.mascot, "报错时显示趣味图标");
                        if ui.button("查看通知记录…").clicked() {
                            self.notices.history = true;
                            *close = true;
                        }
                    }
                    if page.section(&prefs.filter, 1) {
                        ui.add_space(8.);
                        ui.strong("悬停提示");
                        ui.checkbox(&mut o.still, "仅在鼠标静止时显示提示");
                        ui.horizontal_wrapped(|ui| {
                            ui.label("显示延迟");
                            for ms in [0, 250, 500, 1000] {
                                ui.selectable_value(&mut o.delay, ms, format!("{ms} ms"));
                            }
                        });
                    }
                }
                Page::Appearance => {
                    if page.section(&prefs.filter, 0) {
                        ui.strong("界面缩放");
                        ui.weak("调整文字与控件大小，不改变舞台缩放比例。");
                        ui.horizontal_wrapped(|ui| {
                            for pct in [80, 90, 100, 110, 125, 150] {
                                ui.selectable_value(&mut o.scale, pct, format!("{pct}%"));
                            }
                        });
                    }
                    if page.section(&prefs.filter, 1) {
                        ui.add_space(8.);
                        ui.strong("界面过渡动画");
                        ui.horizontal(|ui| {
                            for (time, label) in
                                [(0., "关闭"), (0.08, "快速"), (0.15, "标准"), (0.3, "舒缓")]
                            {
                                ui.selectable_value(&mut o.motion, time, label);
                            }
                        });
                    }
                }
                Page::Storage => {
                    if page.section(&prefs.filter,0){
                        ui.strong("自动保存与恢复");
                        ui.checkbox(&mut o.autosave.enabled,"空闲时自动写回工程");
                        ui.weak("关闭时仍为原生工程保留恢复快照。按 Ctrl+S 保存，标题中的 * 表示尚未保存。");
                        ui.add_enabled_ui(o.autosave.enabled,|ui|{
                        ui.horizontal_wrapped(|ui|{
                            ui.label("空闲间隔");
                            for (ms,label) in [(450,"450 毫秒"),(1000,"1 秒"),(5000,"5 秒"),(15000,"15 秒"),(30000,"30 秒"),(60000,"1 分钟")]{ui.selectable_value(&mut o.autosave.idle_ms,ms,label);}
                        });
                        });
                        ui.horizontal_wrapped(|ui|{
                            ui.label("每工程保留保存时版本");
                            for n in [1,3,5,10,20,50]{ui.selectable_value(&mut o.autosave.keep,n,format!("{n} 份"));}
                        });
                        ui.weak("下次归档时清理超额旧版本，不影响待恢复、保存前或手动快照。");
                        if ui.button("打开恢复中心…").clicked(){self.notices.recovery_requested=true;*close=true;}
                        ui.add_space(10.);
                    }
                    if page.section(&prefs.filter,1){
                    ui.strong("性能与缓存");
                    ui.weak("查看内存、帧耗时，管理视频代理缓存。");
                    if ui.button("性能诊断与视频代理缓存…").clicked() {
                        self.performance.open();
                        *close = true;
                    }
                    }
                }
                _ => unreachable!(),
            }
        });
        if before != *o {
            if before.autosave != o.autosave {
                self.recovery.set_saved_limit(o.autosave.keep);
            }
            if before.scale != o.scale
                || before.motion != o.motion
                || before.delay != o.delay
                || before.still != o.still
                || before.mascot != o.mascot
            {
                o.apply(ui.ctx(), &mut self.notices);
            }
            prefs.warning = match o.save() {
                Ok(()) => String::new(),
                Err(err) => format!("仅本次生效，保存失败：{err}"),
            };
        }
    }
}
