use super::*;
mod keymap;
pub(super) use keymap::{Action, Keymap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Command {
    New,
    Open,
    Save,
    Undo,
    Redo,
    Import,
    Export,
    Play,
    Fit,
    Inspector,
    Agent,
    Help,
    Settings,
    Models,
    Shortcuts,
    AiSettings,
    RefreshEffects,
    Cut,
    Copy,
    Paste,
    PasteHere,
    Duplicate,
    Remove,
    All,
    NoneSelected,
    Invert,
    NewEpisode,
    NewScene,
    CloneScene,
    Front,
    Forward,
    Backward,
    Back,
    Clockwise,
    CounterClockwise,
    HalfTurn,
    FlipH,
    FlipV,
    ResetTransform,
    Detach,
    Visibility,
    ShowAll,
}

#[derive(Clone, Copy)]
struct Entry {
    id: Command,
    group: &'static str,
    name: &'static str,
    keywords: &'static str,
    shortcut: Option<e::KeyboardShortcut>,
}

const fn key(modifiers: e::Modifiers, key: e::Key) -> Option<e::KeyboardShortcut> {
    Some(e::KeyboardShortcut::new(modifiers, key))
}
const TOGGLE_PALETTE: e::KeyboardShortcut =
    e::KeyboardShortcut::new(e::Modifiers::COMMAND, e::Key::K);
const ENTRIES: &[Entry] = &[
    Entry {
        id: Command::Cut,
        group: "编辑",
        name: "剪切对象",
        keywords: "cut",
        shortcut: key(e::Modifiers::COMMAND, e::Key::X),
    },
    Entry {
        id: Command::Copy,
        group: "编辑",
        name: "复制对象",
        keywords: "copy",
        shortcut: key(e::Modifiers::COMMAND, e::Key::C),
    },
    Entry {
        id: Command::Paste,
        group: "编辑",
        name: "粘贴对象",
        keywords: "paste",
        shortcut: key(e::Modifiers::COMMAND, e::Key::V),
    },
    Entry {
        id: Command::PasteHere,
        group: "编辑",
        name: "原位粘贴",
        keywords: "pastehere",
        shortcut: key(e::Modifiers::COMMAND.plus(e::Modifiers::SHIFT), e::Key::V),
    },
    Entry {
        id: Command::Duplicate,
        group: "编辑",
        name: "再制对象",
        keywords: "duplicate",
        shortcut: key(e::Modifiers::COMMAND, e::Key::D),
    },
    Entry {
        id: Command::Remove,
        group: "编辑",
        name: "删除对象",
        keywords: "remove",
        shortcut: key(e::Modifiers::NONE, e::Key::Delete),
    },
    Entry {
        id: Command::All,
        group: "编辑",
        name: "全选顶层对象",
        keywords: "all",
        shortcut: key(e::Modifiers::COMMAND, e::Key::A),
    },
    Entry {
        id: Command::NoneSelected,
        group: "编辑",
        name: "取消勾选",
        keywords: "noneselected",
        shortcut: key(e::Modifiers::COMMAND.plus(e::Modifiers::SHIFT), e::Key::A),
    },
    Entry {
        id: Command::Invert,
        group: "编辑",
        name: "反选顶层对象",
        keywords: "invert",
        shortcut: None,
    },
    Entry {
        id: Command::NewEpisode,
        group: "插入",
        name: "新建分集",
        keywords: "newepisode",
        shortcut: None,
    },
    Entry {
        id: Command::NewScene,
        group: "插入",
        name: "新建场景",
        keywords: "newscene",
        shortcut: None,
    },
    Entry {
        id: Command::CloneScene,
        group: "插入",
        name: "复制当前场景",
        keywords: "clonescene",
        shortcut: None,
    },
    Entry {
        id: Command::Front,
        group: "修改",
        name: "置于顶层",
        keywords: "front",
        shortcut: key(
            e::Modifiers::COMMAND.plus(e::Modifiers::SHIFT),
            e::Key::ArrowUp,
        ),
    },
    Entry {
        id: Command::Forward,
        group: "修改",
        name: "上移一层",
        keywords: "forward",
        shortcut: key(e::Modifiers::COMMAND, e::Key::ArrowUp),
    },
    Entry {
        id: Command::Backward,
        group: "修改",
        name: "下移一层",
        keywords: "backward",
        shortcut: key(e::Modifiers::COMMAND, e::Key::ArrowDown),
    },
    Entry {
        id: Command::Back,
        group: "修改",
        name: "置于底层",
        keywords: "back",
        shortcut: key(
            e::Modifiers::COMMAND.plus(e::Modifiers::SHIFT),
            e::Key::ArrowDown,
        ),
    },
    Entry {
        id: Command::Clockwise,
        group: "修改",
        name: "顺时针旋转90°",
        keywords: "clockwise",
        shortcut: None,
    },
    Entry {
        id: Command::CounterClockwise,
        group: "修改",
        name: "逆时针旋转90°",
        keywords: "counterclockwise",
        shortcut: None,
    },
    Entry {
        id: Command::HalfTurn,
        group: "修改",
        name: "旋转180°",
        keywords: "halfturn",
        shortcut: None,
    },
    Entry {
        id: Command::FlipH,
        group: "修改",
        name: "水平翻转",
        keywords: "fliph",
        shortcut: None,
    },
    Entry {
        id: Command::FlipV,
        group: "修改",
        name: "垂直翻转",
        keywords: "flipv",
        shortcut: None,
    },
    Entry {
        id: Command::ResetTransform,
        group: "修改",
        name: "重置旋转与缩放",
        keywords: "resettransform",
        shortcut: None,
    },
    Entry {
        id: Command::Detach,
        group: "修改",
        name: "解除父级",
        keywords: "detach",
        shortcut: None,
    },
    Entry {
        id: Command::Visibility,
        group: "修改",
        name: "显示／隐藏当前对象",
        keywords: "visibility",
        shortcut: None,
    },
    Entry {
        id: Command::ShowAll,
        group: "修改",
        name: "显示全部对象",
        keywords: "showall",
        shortcut: None,
    },
    Entry {
        id: Command::New,
        group: "文件",
        name: "新建工程…",
        keywords: "new create",
        shortcut: key(e::Modifiers::COMMAND, e::Key::N),
    },
    Entry {
        id: Command::Open,
        group: "文件",
        name: "打开工程…",
        keywords: "open project",
        shortcut: key(e::Modifiers::COMMAND, e::Key::O),
    },
    Entry {
        id: Command::Save,
        group: "文件",
        name: "保存",
        keywords: "save 工程",
        shortcut: key(e::Modifiers::COMMAND, e::Key::S),
    },
    Entry {
        id: Command::Undo,
        group: "编辑",
        name: "撤销",
        keywords: "undo",
        shortcut: key(e::Modifiers::COMMAND, e::Key::Z),
    },
    Entry {
        id: Command::Redo,
        group: "编辑",
        name: "重做",
        keywords: "redo",
        shortcut: key(e::Modifiers::COMMAND.plus(e::Modifiers::SHIFT), e::Key::Z),
    },
    Entry {
        id: Command::Import,
        group: "文件",
        name: "导入动画 / 分层素材…",
        keywords: "import asset fla xfl psd zip",
        shortcut: None,
    },
    Entry {
        id: Command::Export,
        group: "文件",
        name: "导出视频 (MP4 / MOV)…",
        keywords: "export render 视频",
        shortcut: None,
    },
    Entry {
        id: Command::Play,
        group: "控制",
        name: "播放 / 暂停",
        keywords: "play pause 时间轴",
        shortcut: key(e::Modifiers::NONE, e::Key::Space),
    },
    Entry {
        id: Command::Fit,
        group: "视图",
        name: "适配画布",
        keywords: "fit zoom reset 重置缩放",
        shortcut: None,
    },
    Entry {
        id: Command::Inspector,
        group: "视图",
        name: "显示 / 隐藏检查器",
        keywords: "inspector panel 右侧栏 专注",
        shortcut: None,
    },
    Entry {
        id: Command::Agent,
        group: "Agent",
        name: "打开动画助手",
        keywords: "chat 对话 ai",
        shortcut: None,
    },
    Entry {
        id: Command::Help,
        group: "帮助",
        name: "帮助中心",
        keywords: "help 文档 快速入门 使用指南 工作区",
        shortcut: key(e::Modifiers::NONE, e::Key::F1),
    },
    Entry {
        id: Command::Settings,
        group: "文件",
        name: "设置…",
        keywords: "settings preferences 偏好 常规",
        shortcut: key(e::Modifiers::COMMAND, e::Key::Comma),
    },
    Entry {
        id: Command::Models,
        group: "设置",
        name: "模型与服务",
        keywords: "AI 模型中心 api 推理 语音 tts asr",
        shortcut: None,
    },
    Entry {
        id: Command::Shortcuts,
        group: "设置",
        name: "键盘快捷键",
        keywords: "keyboard shortcuts 热键",
        shortcut: None,
    },
    Entry {
        id: Command::AiSettings,
        group: "Agent",
        name: "AI 设置…",
        keywords: "settings 模型 配置",
        shortcut: None,
    },
    Entry {
        id: Command::RefreshEffects,
        group: "特效插件",
        name: "重新扫描并刷新预览",
        keywords: "effects plugins reload refresh",
        shortcut: None,
    },
];

impl Command {
    fn entry(self) -> &'static Entry {
        ENTRIES.iter().find(|item| item.id == self).unwrap()
    }

    pub(super) fn available(self, app: &Studio) -> bool {
        if !app.can_run_commands() {
            return false;
        }
        let open = !app.doc.p.is_null();
        let scene = open && !app.doc.scene().is_null();
        match self {
            Self::New
            | Self::Open
            | Self::Help
            | Self::Settings
            | Self::Models
            | Self::Shortcuts
            | Self::AiSettings
            | Self::RefreshEffects => true,
            Self::Save | Self::Inspector | Self::Agent => open,
            Self::Undo => open && (!app.doc.undo.is_empty() || app.doc.dirty()),
            Self::Redo => open && !app.doc.redo.is_empty(),
            Self::Import | Self::Export | Self::Play | Self::Fit => scene,
            Self::NewScene | Self::NewEpisode => open,
            Self::CloneScene => scene,
            Self::Paste | Self::PasteHere => scene && app.clipboard.is_some(),
            Self::All | Self::Invert | Self::ShowAll => scene && !app.doc.objs().is_empty(),
            Self::NoneSelected => !app.group.is_empty(),
            Self::Detach => app
                .doc
                .selected()
                .is_some_and(|i| !st(&app.doc.objs()[i], "parentId").is_empty()),
            _ => scene && app.doc.selected().is_some(),
        }
    }

    pub(super) fn run(self, app: &mut Studio) -> Result<()> {
        if !self.available(app) {
            return Ok(());
        }
        match self {
            Self::New => {
                if let Some(path) = save_dialog().set_file_name("新工程.aaproj").save_file() {
                    app.open(&path, true)?;
                }
            }
            Self::Open => {
                if let Some(path) = anime_dialog().pick_file() {
                    app.open(&path, false)?;
                }
            }
            Self::Save => {
                if !app.doc.dirty() {
                    app.doc.convert()?;
                }
                app.save_with_recovery()?;
                app.status = format!("已保存 {}", app.doc.path.display());
            }
            Self::Undo | Self::Redo => {
                app.stop();
                app.doc.history(self == Self::Redo)?;
                if let Some(view) = &mut app.view {
                    view.stage.clear();
                }
                app.status = if self == Self::Redo {
                    "已重做上一步".into()
                } else {
                    "已撤销上一步".into()
                };
            }
            Self::Import => app.pick_layered_import(),
            Self::Export => {
                app.stop();
                app.export()?;
            }
            Self::Play => app.playback()?,
            Self::Fit => app.fit_canvas(),
            Self::Inspector => app.inspector_hidden = !app.inspector_hidden,
            Self::Agent => {
                app.inspector_hidden = false;
                app.workspace.request(PanelId::Agent);
            }
            Self::Help => app.help = Some(aa_markdown_ui::HelpCenter::open()),
            Self::Settings => app.preferences.open(settings::Page::General),
            Self::Models => app.preferences.open(settings::Page::Models),
            Self::Shortcuts => app.preferences.open(settings::Page::Keys),
            Self::AiSettings => app.chat.settings(),
            Self::RefreshEffects => app.refresh_effects(),
            other => app.edit_command(other)?,
        }
        Ok(())
    }

    pub(super) fn menu(self, app: &mut Studio, ui: &mut Ui) -> Result<()> {
        let entry = self.entry();
        let mut button = if matches!(self, Self::Fit | Self::Play | Self::Help) {
            e::Button::new((super::menu::mark(false), entry.name))
        } else {
            e::Button::new(entry.name)
        };
        let shortcut = app.keymap.label(ui.ctx(), Action::Cmd(self));
        if !shortcut.is_empty() {
            button = button.shortcut_text(shortcut);
        }
        if ui.add_enabled(self.available(app), button).clicked() {
            ui.close();
            self.run(app)?;
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Palette {
    open: bool,
    focus_search: bool,
    query: String,
    index: usize,
    composing: bool,
}

impl Palette {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }
}

fn matches(entry: &Entry, query: &str) -> bool {
    let group = entry.group.to_ascii_lowercase();
    let name = entry.name.to_ascii_lowercase();
    query.split_whitespace().all(|word| {
        let word = word.to_ascii_lowercase();
        group.contains(&word) || name.contains(&word) || entry.keywords.contains(&word)
    })
}

impl Studio {
    pub(super) fn can_run_commands(&self) -> bool {
        self.closing.request.is_none()
            && self.worker.is_none()
            && self.importing.is_none()
            && self.import_screenplay.is_none()
            && !self.chat.busy()
            && !self.settings_active()
    }

    pub(super) fn open_palette(&mut self) {
        self.palette = Palette {
            open: true,
            focus_search: true,
            ..Default::default()
        };
    }

    pub(super) fn palette_button(&mut self, ui: &mut Ui, reserve_mark: bool) {
        let shortcut = self.keymap.label(ui.ctx(), Action::Palette);
        let button = if reserve_mark {
            e::Button::new((super::menu::mark(false), "搜索命令…"))
        } else {
            e::Button::new("搜索命令…")
        };
        if ui.add(button.shortcut_text(shortcut)).clicked() {
            ui.close();
            self.open_palette();
        }
    }

    pub(super) fn palette_ui(&mut self, ui: &Ui) -> Result<bool> {
        if !self.can_run_commands() {
            self.palette = Palette::default();
            return Ok(false);
        }
        if !self.safeguards.ime_block
            && (self.palette.open || !ui.ctx().egui_wants_keyboard_input())
            && self.keymap.hit(ui, Action::Palette)
        {
            self.palette = Palette {
                open: !self.palette.open,
                focus_search: true,
                ..Default::default()
            };
        }
        if !self.palette.open {
            return Ok(false);
        }
        let ctx = ui.ctx();
        let available = ENTRIES
            .iter()
            .filter(|item| item.id.available(self))
            .collect::<Vec<_>>();
        let state = &mut self.palette;
        let response = e::Modal::new(e::Id::unique("command-palette"))
            .frame(egui::Frame::window(&ctx.global_style()))
            .show(ctx, |ui| {
                ui.set_width(460.);
                ui.heading("快速命令");
                ui.weak("输入中文或关键词，快速执行操作");
                for event in ui.input(|i| i.events.clone()) {
                    match event {
                        e::Event::Ime(e::ImeEvent::Preedit { text, .. }) => {
                            state.composing = !text.is_empty()
                        }
                        e::Event::Ime(e::ImeEvent::Commit(_)) => state.composing = false,
                        _ => {}
                    }
                }
                let (up, down, enter) = if state.composing || self.safeguards.ime_block {
                    (false, false, false)
                } else {
                    ui.input_mut(|i| {
                        (
                            i.consume_key(e::Modifiers::NONE, e::Key::ArrowUp),
                            i.consume_key(e::Modifiers::NONE, e::Key::ArrowDown),
                            i.consume_key(e::Modifiers::NONE, e::Key::Enter),
                        )
                    })
                };
                let search = ui.add(
                    e::TextEdit::singleline(&mut state.query)
                        .hint_text("例如：导入 FLA、保存、Agent 设置")
                        .desired_width(f32::INFINITY),
                );
                if std::mem::take(&mut state.focus_search) {
                    search.request_focus();
                }
                let filtered = available
                    .iter()
                    .filter(|item| matches(item, &state.query))
                    .collect::<Vec<_>>();
                if search.changed() {
                    state.index = 0;
                }
                let len = filtered.len();
                state.index = navigate(state.index, len, up, down);
                let mut selected = enter
                    .then(|| filtered.get(state.index).map(|entry| entry.id))
                    .flatten();
                ui.separator();
                e::ScrollArea::vertical()
                    .id_salt("command-results")
                    .max_height(278.)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if len == 0 {
                            ui.weak("没有匹配的可用命令");
                        }
                        for (i, item) in filtered.iter().enumerate() {
                            let mut row =
                                e::Button::new(format!("{}  /  {}", item.group, item.name))
                                    .selected(state.index == i)
                                    .min_size(vec2(ui.available_width(), 28.));
                            let shortcut = self.keymap.label(ctx, Action::Cmd(item.id));
                            if !shortcut.is_empty() {
                                row = row.shortcut_text(shortcut);
                            }
                            let response = ui.add(row);
                            if response.clicked() {
                                selected = Some(item.id);
                            }
                            if i == state.index && (up || down || search.changed()) {
                                response.scroll_to_me(None);
                            }
                        }
                    });
                ui.separator();
                ui.weak("↑ ↓ 选择    Enter 执行    Esc 关闭");
                selected
            });
        if response.inner.is_some() || (!self.palette.composing && response.should_close()) {
            self.palette = Palette::default();
        }
        if let Some(command) = response.inner {
            command.run(self)?;
        }
        // Suppress canvas/delete shortcuts for this whole frame, even when closing.
        Ok(true)
    }

    pub(super) fn command_shortcuts(&mut self, ui: &Ui) -> Result<()> {
        for item in ENTRIES.iter().rev() {
            // Delete also handles path points and recording guards in the canvas.
            if item.id == Command::Remove {
                continue;
            }
            if self.path_editor.is_some()
                && matches!(item.group, "编辑" | "插入" | "修改")
                && !matches!(item.id, Command::Undo | Command::Redo)
            {
                continue;
            }
            if self.keymap.hit(ui, Action::Cmd(item.id)) {
                item.id.run(self)?;
                break;
            }
        }
        Ok(())
    }
}

fn navigate(index: usize, len: usize, up: bool, down: bool) -> usize {
    if len == 0 {
        return 0;
    }
    let index = index.min(len - 1);
    match (up, down) {
        (true, false) => index.checked_sub(1).unwrap_or(len - 1),
        (false, true) => (index + 1) % len,
        _ => index,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_catalog_search_and_context() {
        let mut ids = std::collections::HashSet::new();
        assert!(ENTRIES.iter().all(|entry| ids.insert(entry.id)));
        assert!(matches(Command::Import.entry(), "导入 FLA"));
        assert!(matches(Command::AiSettings.entry(), "agent 模型"));
        assert!(!matches(Command::Save.entry(), "导入 fla"));
        let mut app = Studio::default();
        assert!(!Command::Save.available(&app));
        assert!(Command::Open.available(&app));
        app.chat.settings();
        assert!(!Command::Open.available(&app));
        assert_eq!(navigate(0, 3, true, false), 2);
        assert_eq!(navigate(2, 3, false, true), 0);
        assert_eq!(navigate(2, 0, false, true), 0);
    }
    #[test]
    fn palette_accepts_keyboard_search_and_executes_selection() -> Result<()> {
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/stage.aaproj");
        let mut app = Studio {
            doc: Document::open(&project)?,
            inspector_hidden: true,
            ..Default::default()
        };
        let ctx = e::Context::default();
        let key = |key, modifiers| e::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        for events in [
            vec![key(e::Key::K, e::Modifiers::COMMAND)],
            vec![e::Event::Text("动画助手".into())],
            vec![key(e::Key::Enter, e::Modifiers::NONE)],
        ] {
            let input = e::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 620.))),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| assert!(app.palette_ui(ui).unwrap()))
                .drop_without_applying_deltas();
        }
        assert!(!app.palette.is_open());
        assert!(!app.inspector_hidden);
        app.workspace.update();
        assert!(app.workspace.visible(PanelId::Agent));
        Ok(())
    }
}
