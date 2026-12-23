use super::*;
use e::{Key, KeyboardShortcut as Shortcut, Modifiers};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum Action {
    Cmd(Command),
    Palette,
    In,
    Out,
    Exit,
    Move(Key, bool),
}
struct Row {
    action: Action,
    group: &'static str,
    name: &'static str,
    keys: Vec<Shortcut>,
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Stored {
    key: String,
    ctrl: bool,
    shift: bool,
    alt: bool,
}
type FileMap = std::collections::BTreeMap<String, Vec<Stored>>;

fn chord(key: Key, m: Modifiers) -> Shortcut {
    Shortcut::new(
        Modifiers {
            command: m.command || m.ctrl,
            shift: m.shift,
            alt: m.alt,
            ..Modifiers::NONE
        },
        key,
    )
}
fn pressed(event: &e::Event) -> Option<Shortcut> {
    match event {
        e::Event::Key {
            key:
                Key::ControlLeft
                | Key::ControlRight
                | Key::ShiftLeft
                | Key::ShiftRight
                | Key::AltLeft
                | Key::AltRight
                | Key::SuperLeft
                | Key::SuperRight,
            ..
        } => None,
        e::Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => Some(chord(*key, *modifiers)),
        // winit can replace clipboard keystrokes with semantic events.
        e::Event::Copy => key(Modifiers::COMMAND, Key::C),
        e::Event::Cut => key(Modifiers::COMMAND, Key::X),
        e::Event::Paste(_) => key(Modifiers::COMMAND, Key::V),
        _ => None,
    }
}
pub(in crate::desktop) struct Keymap {
    rows: Vec<Row>,
    recording: Option<(usize, usize)>,
    note: String,
}
impl Default for Keymap {
    fn default() -> Self {
        let mut rows = vec![];
        let mut add = |action, group, name, default: Option<Shortcut>| {
            rows.push(Row {
                action,
                group,
                name,
                keys: default.into_iter().collect(),
            })
        };
        add(Action::Palette, "命令", "搜索命令", Some(TOGGLE_PALETTE));
        for item in ENTRIES {
            add(Action::Cmd(item.id), item.group, item.name, item.shortcut);
        }
        add(Action::In, "控制", "设置入点", key(Modifiers::NONE, Key::I));
        add(
            Action::Out,
            "控制",
            "设置出点",
            key(Modifiers::NONE, Key::O),
        );
        add(
            Action::Exit,
            "路径",
            "退出路径编辑",
            key(Modifiers::NONE, Key::Escape),
        );
        for (k, small, large) in [
            (Key::ArrowLeft, "向左微移", "向左移动 10 个单位"),
            (Key::ArrowRight, "向右微移", "向右移动 10 个单位"),
            (Key::ArrowUp, "向上微移", "向上移动 10 个单位"),
            (Key::ArrowDown, "向下微移", "向下移动 10 个单位"),
        ] {
            add(
                Action::Move(k, false),
                "方向键",
                small,
                key(Modifiers::NONE, k),
            );
            add(
                Action::Move(k, true),
                "方向键",
                large,
                key(Modifiers::SHIFT, k),
            );
        }
        Self {
            rows,
            recording: None,
            note: String::new(),
        }
    }
}
impl Keymap {
    fn path() -> Result<PathBuf> {
        Ok(
            PathBuf::from(std::env::var_os("LOCALAPPDATA").context("找不到用户目录")?)
                .join("AnimationAgent/keymap.json"),
        )
    }
    pub(in crate::desktop) fn load() -> Self {
        match Self::path().and_then(|p| Self::read(&p)) {
            Ok(map) => map,
            Err(err) => Self {
                note: format!("快捷键加载失败，使用默认值：{err}"),
                ..Self::default()
            },
        }
    }
    fn read(path: &Path) -> Result<Self> {
        Self::parse(path, false)
    }
    fn parse(path: &Path, import: bool) -> Result<Self> {
        let mut map = Self::default();
        if !import && !path.try_exists()? {
            return Ok(map);
        }
        let data: FileMap = serde_json::from_slice(&std::fs::read(path)?)?;
        if import {
            anyhow::ensure!(!data.is_empty(), "快捷键文件为空");
            for id in data.keys() {
                anyhow::ensure!(
                    map.rows.iter().any(|r| format!("{:?}", r.action) == *id),
                    "未知操作：{id}"
                );
            }
        }
        let mut seen = vec![];
        for row in &mut map.rows {
            if let Some(keys) = data.get(&format!("{:?}", row.action)) {
                anyhow::ensure!(keys.len() <= 2, "快捷键数量超限");
                row.keys.clear();
                for v in keys {
                    let key = Key::from_name(&v.key).context("未知按键")?;
                    anyhow::ensure!(
                        pressed(&e::Event::Key {
                            key,
                            pressed: true,
                            repeat: false,
                            physical_key: None,
                            modifiers: Modifiers::NONE
                        })
                        .is_some(),
                        "不能单独绑定修饰键"
                    );
                    row.keys.push(chord(
                        key,
                        Modifiers {
                            command: v.ctrl,
                            shift: v.shift,
                            alt: v.alt,
                            ..Modifiers::NONE
                        },
                    ));
                }
            }
            for &s in &row.keys {
                anyhow::ensure!(!seen.contains(&s), "重复的快捷键");
                seen.push(s);
            }
        }
        Ok(map)
    }
    fn save(&self, path: &Path) -> Result<()> {
        let data: FileMap = self
            .rows
            .iter()
            .map(|r| {
                (
                    format!("{:?}", r.action),
                    r.keys
                        .iter()
                        .map(|s| Stored {
                            key: s.logical_key.name().into(),
                            ctrl: s.modifiers.command,
                            shift: s.modifiers.shift,
                            alt: s.modifiers.alt,
                        })
                        .collect(),
                )
            })
            .collect();
        let dir = path.parent().context("无效配置路径")?;
        std::fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut file, &data)?;
        file.persist(path)?;
        Ok(())
    }
    fn restore(&mut self, index: usize, path: &Path) -> Result<()> {
        let keys = Self::default().rows[index].keys.clone();
        for (i, row) in self.rows.iter().enumerate() {
            if i != index && row.keys.iter().any(|k| keys.contains(k)) {
                anyhow::bail!("默认快捷键已用于「{}」", row.name);
            }
        }
        let old = std::mem::replace(&mut self.rows[index].keys, keys);
        if let Err(err) = self.save(path) {
            self.rows[index].keys = old;
            return Err(err);
        }
        Ok(())
    }
    fn change(
        &mut self,
        index: usize,
        slot: usize,
        value: Option<Shortcut>,
        path: &Path,
    ) -> Result<()> {
        anyhow::ensure!(
            slot < 2
                && (slot < self.rows[index].keys.len()
                    || (slot == self.rows[index].keys.len() && value.is_some())),
            "无效的快捷键槽位"
        );
        if let Some(s) = value {
            for (i, row) in self.rows.iter().enumerate() {
                if row
                    .keys
                    .iter()
                    .enumerate()
                    .any(|(j, k)| *k == s && (i, j) != (index, slot))
                {
                    anyhow::bail!("该快捷键已用于「{}」", row.name);
                }
            }
        }
        let keys = &mut self.rows[index].keys;
        let old = keys.clone();
        match value {
            Some(s) if slot == keys.len() && slot < 2 => keys.push(s),
            Some(s) => keys[slot] = s,
            None => {
                keys.remove(slot);
            }
        }
        if let Err(err) = self.save(path) {
            self.rows[index].keys = old;
            return Err(err);
        }
        Ok(())
    }
    fn update(&mut self, i: usize, j: usize, value: Option<Shortcut>) {
        self.recording = None;
        self.note = match Self::path().and_then(|p| self.change(i, j, value, &p)) {
            Ok(()) => "已保存".into(),
            Err(e) => format!("未修改：{e}"),
        };
    }
    pub(in crate::desktop) fn cancel(&mut self) {
        self.recording = None;
    }
    pub(in crate::desktop) fn capture(&mut self, ui: &Ui) {
        let Some((i, j)) = self.recording else { return };
        let event = ui.input_mut(|input| {
            let s = input.events.iter().find_map(|ev| match ev {
                e::Event::Key { repeat: true, .. } => None,
                e::Event::Paste(_) => Some(chord(Key::V, input.modifiers | Modifiers::COMMAND)),
                _ => pressed(ev),
            });
            input.events.retain(|ev| {
                !matches!(
                    ev,
                    e::Event::Key { pressed: true, .. }
                        | e::Event::Text(_)
                        | e::Event::Paste(_)
                        | e::Event::Copy
                        | e::Event::Cut
                )
            });
            s
        });
        if let Some(s) = event {
            if s.logical_key == Key::Escape && s.modifiers.is_none() {
                self.cancel();
            } else {
                self.update(i, j, Some(s));
            }
        }
    }
    pub(in crate::desktop) fn hit(&self, ui: &Ui, action: Action) -> bool {
        let Some(row) = self.rows.iter().find(|r| r.action == action) else {
            return false;
        };
        !row.keys.is_empty()
            && ui.input(|i| {
                i.events.iter().any(|ev| {
                    let key = match ev {
                        e::Event::Paste(_) => Some(chord(Key::V, i.modifiers | Modifiers::COMMAND)),
                        _ => pressed(ev),
                    };
                    key.is_some_and(|s| row.keys.contains(&s))
                })
            })
    }
    pub(in crate::desktop) fn movement(&self, ui: &Ui) -> (f32, f32) {
        let step = |k| {
            if self.hit(ui, Action::Move(k, true)) {
                10.
            } else if self.hit(ui, Action::Move(k, false)) {
                1.
            } else {
                0.
            }
        };
        (
            step(Key::ArrowRight) - step(Key::ArrowLeft),
            step(Key::ArrowDown) - step(Key::ArrowUp),
        )
    }
    pub(in crate::desktop) fn label(&self, ctx: &e::Context, action: Action) -> String {
        self.rows
            .iter()
            .find(|r| r.action == action)
            .and_then(|r| r.keys.first())
            .map(|s| ctx.format_shortcut(s))
            .unwrap_or_default()
    }
    pub(in crate::desktop) fn editor(&mut self, ui: &mut Ui, query: &mut String, h: f32) {
        ui.horizontal(|ui| {
            if ui
                .add(
                    e::TextEdit::singleline(query)
                        .hint_text("搜索操作或按键")
                        .desired_width((ui.available_width() - 222.).max(100.)),
                )
                .has_focus()
            {
                self.cancel();
            }
            let picker = || rfd::FileDialog::new().add_filter("快捷键 JSON", &["json"]);
            if ui
                .button("导入")
                .on_hover_text("替换整个方案，缺省操作恢复默认")
                .clicked()
            {
                self.cancel();
                if let Some(path) = picker().pick_file() {
                    match Self::parse(&path, true).and_then(|map| {
                        map.save(&Self::path()?)?;
                        Ok(map)
                    }) {
                        Ok(map) => {
                            *self = map;
                            self.note = "已导入快捷键".into()
                        }
                        Err(err) => self.note = format!("导入失败，未修改：{err}"),
                    }
                }
            }
            if ui.button("导出").clicked() {
                self.cancel();
                if let Some(path) = picker().set_file_name("keymap.json").save_file() {
                    self.note = match self.save(&path) {
                        Ok(()) => "已导出快捷键".into(),
                        Err(err) => format!("导出失败：{err}"),
                    };
                }
            }
            ui.menu_button("恢复默认", |ui| {
                if ui.button("确认恢复全部快捷键").clicked() {
                    let map = Self::default();
                    match Self::path().and_then(|p| map.save(&p)) {
                        Ok(()) => *self = map,
                        Err(e) => self.note = e.to_string(),
                    }
                    ui.close();
                }
            });
        });
        if let Some((i, _)) = self.recording {
            ui.strong(format!("「{}」按下新组合键，Esc 取消", self.rows[i].name));
        } else if self.note.is_empty() {
            ui.weak("点击录入快捷键，设置第一组后可添加第二组。修改自动保存。");
        } else {
            ui.label(&self.note);
        }
        ui.separator();
        let mut clear = None;
        let mut restore = None;
        let defaults = Self::default();
        e::ScrollArea::vertical()
            .max_height(h - 75.)
            .show(ui, |ui| {
                let mut found = false;
                for (i, row) in self.rows.iter().enumerate() {
                    let labels: Vec<_> = row
                        .keys
                        .iter()
                        .map(|s| ui.ctx().format_shortcut(s))
                        .collect();
                    let text =
                        format!("{} {} {}", row.group, row.name, labels.join(" ")).to_lowercase();
                    if !query
                        .split_whitespace()
                        .all(|q| text.contains(&q.to_lowercase()))
                    {
                        continue;
                    }
                    found = true;
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            let w = ui.available_width() - 56.;
                            if ui
                                .add_enabled(
                                    row.keys != defaults.rows[i].keys,
                                    e::Button::new("恢复"),
                                )
                                .on_hover_text("恢复此操作的默认快捷键")
                                .clicked()
                            {
                                restore = Some(i);
                            }
                            let slot = ((w - 180.) / 2.).clamp(105., 190.);
                            ui.add_sized(
                                [(w - 2. * slot - 24.).max(65.), 30.],
                                e::Label::new(format!("{}  /  {}", row.group, row.name)).truncate(),
                            )
                            .on_hover_text(row.name);
                            for j in 0..(row.keys.len() + 1).min(2) {
                                let active = self.recording == Some((i, j));
                                let label = if active {
                                    "请按键…"
                                } else if let Some(k) = labels.get(j) {
                                    k
                                } else if j == 0 {
                                    "设置快捷键"
                                } else {
                                    "+ 第二组"
                                };
                                if ui
                                    .add_sized(
                                        [slot - 36., 28.],
                                        e::Button::new(label).selected(active).truncate(),
                                    )
                                    .on_hover_text(label)
                                    .clicked()
                                {
                                    self.recording = (!active).then_some((i, j));
                                    self.note.clear();
                                }
                                if j < labels.len()
                                    && ui.small_button("×").on_hover_text("清除快捷键").clicked()
                                {
                                    clear = Some((i, j));
                                }
                            }
                        })
                    });
                    ui.separator();
                }
                if !found {
                    ui.weak("没有匹配的操作");
                }
            });
        if let Some(i) = restore {
            self.cancel();
            self.note = match Self::path().and_then(|path| self.restore(i, &path)) {
                Ok(()) => "已恢复此操作".into(),
                Err(err) => format!("未修改：{err}"),
            };
        }
        if let Some((i, j)) = clear {
            self.update(i, j, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn down(key: Key, modifiers: Modifiers) -> e::Event {
        e::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }
    #[test]
    fn two_slots_persist_promote_and_reject_conflicts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("keymap.json");
        let mut map = Keymap::default();
        let action = Action::Cmd(Command::Models);
        let i = map.rows.iter().position(|r| r.action == action).unwrap();
        let first = chord(Key::F7, Modifiers::CTRL);
        let second = chord(Key::F8, Modifiers::ALT);
        assert!(map.change(i, 1, Some(second), &path).is_err());
        map.change(i, 0, Some(first), &path)?;
        assert!(map.change(i, 1, Some(first), &path).is_err());
        assert!(map.change(i, 1, Some(TOGGLE_PALETTE), &path).is_err());
        map.change(i, 1, Some(second), &path)?;
        let mut map = Keymap::read(&path)?;
        assert_eq!(map.rows[i].keys, [first, second]);
        for (key, mods, hit) in [
            (Key::F7, Modifiers::CTRL, true),
            (Key::F8, Modifiers::ALT, true),
            (Key::F7, Modifiers::CTRL | Modifiers::SHIFT, false),
        ] {
            let input = e::RawInput {
                events: vec![down(key, mods)],
                ..Default::default()
            };
            e::Context::default()
                .run_ui(input, |ui| assert_eq!(map.hit(ui, action), hit))
                .drop_without_applying_deltas();
        }
        map.change(i, 0, None, &path)?;
        assert_eq!(Keymap::read(&path)?.rows[i].keys, [second]);
        assert!(map.change(i, 0, None, dir.path()).is_err());
        assert_eq!(map.rows[i].keys, [second]);
        map.change(i, 0, None, &path)?;
        assert!(Keymap::read(&path)?.rows[i].keys.is_empty());
        Ok(())
    }
    #[test]
    fn import_and_restore_one() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("map.json");
        let mut map = Keymap::default();
        map.change(0, 0, None, &path)?;
        let mut map = Keymap::parse(&path, true)?;
        assert!(map.rows[0].keys.is_empty());
        assert!(map.restore(0, dir.path()).is_err());
        assert!(map.rows[0].keys.is_empty());
        map.restore(0, &path)?;
        assert_eq!(Keymap::read(&path)?.rows[0].keys, [TOGGLE_PALETTE]);
        std::fs::write(&path, r#"{"unknown":[]}"#)?;
        assert!(Keymap::parse(&path, true).is_err());
        Ok(())
    }
    #[test]
    fn escape_cancels_capture_only() {
        let mut map = Keymap::default();
        map.recording = Some((0, 0));
        assert!(pressed(&down(Key::ControlLeft, Modifiers::CTRL)).is_none());
        let input = e::RawInput {
            events: vec![down(Key::Escape, Modifiers::NONE)],
            ..Default::default()
        };
        e::Context::default()
            .run_ui(input, |ui| {
                map.capture(ui);
                assert!(!ui.input(|i| i.key_pressed(Key::Escape)));
            })
            .drop_without_applying_deltas();
        assert!(map.recording.is_none());
        assert_eq!(map.rows[0].keys, [TOGGLE_PALETTE]);
    }
}
