use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeSet;

pub(super) const WORKSPACE_LAYOUT_VERSION: u32 = 1;
pub(super) const TOOL_COLUMN_WIDTH: f32 = 42.0;
pub(super) const TOP_BAR_HEIGHT: f32 = 38.0;
pub(super) const DOCUMENT_BAR_HEIGHT: f32 = 32.0;
pub(super) const STATUS_BAR_HEIGHT: f32 = 24.0;
pub(super) const DEFAULT_LEFT_DOCK_SIZE: f32 = 240.0;
pub(super) const DEFAULT_RIGHT_DOCK_SIZE: f32 = 300.0;
pub(super) const DEFAULT_TOP_DOCK_SIZE: f32 = 160.0;
pub(super) const DEFAULT_BOTTOM_DOCK_SIZE: f32 = 220.0;
pub(super) const MIN_DOCK_SIZE: f32 = 80.0;
pub(super) const MAX_DOCK_SIZE: f32 = 4000.0;
pub(super) const DEFAULT_GROUP_SHARE: f32 = 1.0;
pub(super) const MIN_GROUP_SHARE: f32 = 0.05;
pub(super) const MAX_GROUP_SHARE: f32 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum WorkspaceKind {
    Animation,
    Intelligent,
    AssetEditing,
    VideoEditing,
    Effects,
}

impl WorkspaceKind {
    pub(super) const ALL: [WorkspaceKind; 5] = [
        WorkspaceKind::Animation,
        WorkspaceKind::Intelligent,
        WorkspaceKind::AssetEditing,
        WorkspaceKind::VideoEditing,
        WorkspaceKind::Effects,
    ];

    pub(super) fn id(self) -> &'static str {
        match self {
            WorkspaceKind::Animation => "animation",
            WorkspaceKind::Intelligent => "intelligent",
            WorkspaceKind::AssetEditing => "asset_editing",
            WorkspaceKind::VideoEditing => "video_editing",
            WorkspaceKind::Effects => "effects",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            WorkspaceKind::Animation => "动画制作",
            WorkspaceKind::Intelligent => "智能制作",
            WorkspaceKind::AssetEditing => "素材编辑",
            WorkspaceKind::VideoEditing => "视频剪辑",
            WorkspaceKind::Effects => "特效制作",
        }
    }

    pub(super) fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }
}

impl Serialize for WorkspaceKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for WorkspaceKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Self::from_id(&id)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown workspace kind {id}")))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum PanelId {
    Project,
    Layers,
    Assets,
    Actors,
    Properties,
    Library,
    Script,
    Agent,
    Voice,
    Effects,
    Parameters,
    Motion,
    Character,
}

impl PanelId {
    pub(super) const ALL: [PanelId; 13] = [
        PanelId::Project,
        PanelId::Layers,
        PanelId::Assets,
        PanelId::Actors,
        PanelId::Properties,
        PanelId::Library,
        PanelId::Script,
        PanelId::Agent,
        PanelId::Voice,
        PanelId::Effects,
        PanelId::Parameters,
        PanelId::Motion,
        PanelId::Character,
    ];

    pub(super) fn id(self) -> &'static str {
        match self {
            PanelId::Project => "project",
            PanelId::Layers => "layers",
            PanelId::Assets => "assets",
            PanelId::Actors => "actors",
            PanelId::Properties => "properties",
            PanelId::Library => "library",
            PanelId::Script => "script",
            PanelId::Agent => "agent",
            PanelId::Voice => "voice",
            PanelId::Effects => "effects",
            PanelId::Parameters => "parameters",
            PanelId::Motion => "motion",
            PanelId::Character => "character",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            PanelId::Project => "工程",
            PanelId::Layers => "图层",
            PanelId::Assets => "素材",
            PanelId::Actors => "人物",
            PanelId::Properties => "属性",
            PanelId::Library => "元件库",
            PanelId::Script => "剧本",
            PanelId::Agent => "Agent",
            PanelId::Voice => "配音",
            PanelId::Effects => "特效",
            PanelId::Parameters => "参数",
            PanelId::Motion => "动作",
            PanelId::Character => "人物模型",
        }
    }

    pub(super) fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|panel| panel.id() == id)
    }
}

impl Serialize for PanelId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for PanelId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Self::from_id(&id).ok_or_else(|| serde::de::Error::custom(format!("unknown panel id {id}")))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum DockSide {
    Left,
    Right,
    Top,
    Bottom,
}

impl DockSide {
    pub(super) const ALL: [DockSide; 4] = [
        DockSide::Left,
        DockSide::Right,
        DockSide::Top,
        DockSide::Bottom,
    ];

    pub(super) fn default_size(self) -> f32 {
        match self {
            DockSide::Left => DEFAULT_LEFT_DOCK_SIZE,
            DockSide::Right => DEFAULT_RIGHT_DOCK_SIZE,
            DockSide::Top => DEFAULT_TOP_DOCK_SIZE,
            DockSide::Bottom => DEFAULT_BOTTOM_DOCK_SIZE,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum CenterMode {
    Stage,
    CurrentShot,
    SymbolEditor,
    VideoPreview,
    EffectsPreview,
}

impl CenterMode {
    pub(super) fn id(self) -> &'static str {
        match self {
            CenterMode::Stage => "stage",
            CenterMode::CurrentShot => "current_shot",
            CenterMode::SymbolEditor => "symbol_editor",
            CenterMode::VideoPreview => "video_preview",
            CenterMode::EffectsPreview => "effects_preview",
        }
    }

    pub(super) fn from_id(id: &str) -> Option<Self> {
        [
            CenterMode::Stage,
            CenterMode::CurrentShot,
            CenterMode::SymbolEditor,
            CenterMode::VideoPreview,
            CenterMode::EffectsPreview,
        ]
        .into_iter()
        .find(|mode| mode.id() == id)
    }
}

impl Serialize for CenterMode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for CenterMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Self::from_id(&id)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown center mode {id}")))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum TimelineMode {
    Layers,
    Shots,
    Symbol,
    Clips,
    Effects,
}

impl TimelineMode {
    pub(super) fn id(self) -> &'static str {
        match self {
            TimelineMode::Layers => "layers",
            TimelineMode::Shots => "shots",
            TimelineMode::Symbol => "symbol",
            TimelineMode::Clips => "clips",
            TimelineMode::Effects => "effects",
        }
    }

    pub(super) fn from_id(id: &str) -> Option<Self> {
        [
            TimelineMode::Layers,
            TimelineMode::Shots,
            TimelineMode::Symbol,
            TimelineMode::Clips,
            TimelineMode::Effects,
        ]
        .into_iter()
        .find(|mode| mode.id() == id)
    }
}

impl Serialize for TimelineMode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for TimelineMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Self::from_id(&id)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown timeline mode {id}")))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct TabGroup {
    #[serde(deserialize_with = "lenient_panels")]
    pub(super) panels: Vec<PanelId>,
    #[serde(deserialize_with = "lenient_active")]
    pub(super) active: Option<PanelId>,
    pub(super) share: f32,
}

impl Default for TabGroup {
    fn default() -> Self {
        Self {
            panels: Vec::new(),
            active: None,
            share: DEFAULT_GROUP_SHARE,
        }
    }
}

impl TabGroup {
    fn new(panels: &[PanelId], active: PanelId, share: f32) -> Self {
        Self {
            panels: panels.to_vec(),
            active: Some(active),
            share,
        }
    }

    pub(super) fn active_panel(&self) -> Option<PanelId> {
        self.active
            .filter(|panel| self.panels.contains(panel))
            .or_else(|| self.panels.first().copied())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Dock {
    pub(super) groups: Vec<TabGroup>,
    pub(super) size: f32,
}

impl Dock {
    fn empty(size: f32) -> Self {
        Self {
            groups: Vec::new(),
            size,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(super) struct WorkspaceLayout {
    pub(super) version: u32,
    pub(super) kind: WorkspaceKind,
    pub(super) left: Dock,
    pub(super) right: Dock,
    pub(super) top: Dock,
    pub(super) bottom: Dock,
    pub(super) center: CenterMode,
    pub(super) timeline: TimelineMode,
    pub(super) tools_visible: bool,
}

#[derive(Deserialize)]
struct WorkspaceLayoutFile {
    #[serde(default = "current_layout_version")]
    version: u32,
    kind: WorkspaceKind,
    #[serde(default)]
    left: Dock,
    #[serde(default)]
    right: Dock,
    #[serde(default)]
    top: Dock,
    #[serde(default)]
    bottom: Dock,
    center: CenterMode,
    timeline: TimelineMode,
    #[serde(default = "default_tools_visible")]
    tools_visible: bool,
}

fn current_layout_version() -> u32 {
    WORKSPACE_LAYOUT_VERSION
}

fn default_tools_visible() -> bool {
    true
}

impl Default for WorkspaceLayout {
    fn default() -> Self {
        Self::preset(WorkspaceKind::Animation)
    }
}

impl WorkspaceLayout {
    pub(super) fn preset(kind: WorkspaceKind) -> Self {
        let (panels, active, center, timeline) = match kind {
            WorkspaceKind::Animation => (
                &[PanelId::Properties, PanelId::Library, PanelId::Actors][..],
                PanelId::Properties,
                CenterMode::Stage,
                TimelineMode::Layers,
            ),
            WorkspaceKind::Intelligent => (
                &[PanelId::Script, PanelId::Agent, PanelId::Voice][..],
                PanelId::Script,
                CenterMode::CurrentShot,
                TimelineMode::Shots,
            ),
            WorkspaceKind::AssetEditing => (
                &[PanelId::Properties, PanelId::Library, PanelId::Layers][..],
                PanelId::Properties,
                CenterMode::SymbolEditor,
                TimelineMode::Symbol,
            ),
            WorkspaceKind::VideoEditing => (
                &[PanelId::Assets, PanelId::Properties, PanelId::Voice][..],
                PanelId::Assets,
                CenterMode::VideoPreview,
                TimelineMode::Clips,
            ),
            WorkspaceKind::Effects => (
                &[PanelId::Effects, PanelId::Parameters, PanelId::Properties][..],
                PanelId::Effects,
                CenterMode::EffectsPreview,
                TimelineMode::Effects,
            ),
        };
        Self {
            version: WORKSPACE_LAYOUT_VERSION,
            kind,
            left: Dock::empty(DEFAULT_LEFT_DOCK_SIZE),
            right: Dock {
                groups: vec![TabGroup::new(panels, active, DEFAULT_GROUP_SHARE)],
                size: DEFAULT_RIGHT_DOCK_SIZE,
            },
            top: Dock::empty(DEFAULT_TOP_DOCK_SIZE),
            bottom: Dock::empty(DEFAULT_BOTTOM_DOCK_SIZE),
            center,
            timeline,
            tools_visible: true,
        }
    }

    pub(super) fn reset(&mut self) {
        *self = Self::preset(self.kind);
    }

    pub(super) fn normalize(&mut self) {
        let mut seen = BTreeSet::new();
        for side in DockSide::ALL {
            let dock = self.dock_mut(side);
            if !valid_dock_size(dock.size) {
                dock.size = side.default_size();
            }
            for group in &mut dock.groups {
                group.panels.retain(|panel| seen.insert(*panel));
                if !valid_group_share(group.share) {
                    group.share = DEFAULT_GROUP_SHARE;
                }
                if !group
                    .active
                    .is_some_and(|panel| group.panels.contains(&panel))
                {
                    group.active = group.panels.first().copied();
                }
            }
            dock.groups.retain(|group| !group.panels.is_empty());
        }
    }

    pub(super) fn dock(&self, side: DockSide) -> &Dock {
        match side {
            DockSide::Left => &self.left,
            DockSide::Right => &self.right,
            DockSide::Top => &self.top,
            DockSide::Bottom => &self.bottom,
        }
    }

    pub(super) fn dock_mut(&mut self, side: DockSide) -> &mut Dock {
        match side {
            DockSide::Left => &mut self.left,
            DockSide::Right => &mut self.right,
            DockSide::Top => &mut self.top,
            DockSide::Bottom => &mut self.bottom,
        }
    }
}

impl<'de> Deserialize<'de> for WorkspaceLayout {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let file = WorkspaceLayoutFile::deserialize(deserializer)?;
        let mut layout = Self {
            version: file.version,
            kind: file.kind,
            left: file.left,
            right: file.right,
            top: file.top,
            bottom: file.bottom,
            center: file.center,
            timeline: file.timeline,
            tools_visible: file.tools_visible,
        };
        layout.normalize();
        Ok(layout)
    }
}

fn valid_dock_size(size: f32) -> bool {
    size.is_finite() && (MIN_DOCK_SIZE..=MAX_DOCK_SIZE).contains(&size)
}

fn valid_group_share(share: f32) -> bool {
    share.is_finite() && (MIN_GROUP_SHARE..=MAX_GROUP_SHARE).contains(&share)
}

fn lenient_panels<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<PanelId>, D::Error> {
    let raw = Option::<Vec<serde_json::Value>>::deserialize(deserializer)?;
    Ok(raw
        .unwrap_or_default()
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect())
}

fn lenient_active<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<PanelId>, D::Error> {
    let raw = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(raw.and_then(|value| serde_json::from_value(value).ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_tabs(kind: WorkspaceKind) -> (&'static [PanelId], PanelId) {
        match kind {
            WorkspaceKind::Animation => (
                &[PanelId::Properties, PanelId::Library, PanelId::Actors],
                PanelId::Properties,
            ),
            WorkspaceKind::Intelligent => (
                &[PanelId::Script, PanelId::Agent, PanelId::Voice],
                PanelId::Script,
            ),
            WorkspaceKind::AssetEditing => (
                &[PanelId::Properties, PanelId::Library, PanelId::Layers],
                PanelId::Properties,
            ),
            WorkspaceKind::VideoEditing => (
                &[PanelId::Assets, PanelId::Properties, PanelId::Voice],
                PanelId::Assets,
            ),
            WorkspaceKind::Effects => (
                &[PanelId::Effects, PanelId::Parameters, PanelId::Properties],
                PanelId::Effects,
            ),
        }
    }

    #[test]
    fn all_built_in_workspaces_can_be_created() {
        for kind in WorkspaceKind::ALL {
            let layout = WorkspaceLayout::preset(kind);
            assert_eq!(layout.version, WORKSPACE_LAYOUT_VERSION);
            assert_eq!(layout.kind, kind);
            assert!(layout.tools_visible);
        }
    }

    #[test]
    fn default_tabs_and_active_tabs_match_design() {
        for kind in WorkspaceKind::ALL {
            let layout = WorkspaceLayout::preset(kind);
            let (panels, active) = default_tabs(kind);
            assert!(layout.left.groups.is_empty());
            assert!(layout.top.groups.is_empty());
            assert!(layout.bottom.groups.is_empty());
            assert_eq!(layout.right.groups.len(), 1);
            let group = &layout.right.groups[0];
            assert_eq!(group.panels, panels);
            assert_eq!(group.active, Some(active));
            assert_eq!(group.active_panel(), Some(active));
        }
    }

    #[test]
    fn default_center_and_timeline_modes_match_design() {
        let expected = [
            (
                WorkspaceKind::Animation,
                CenterMode::Stage,
                TimelineMode::Layers,
            ),
            (
                WorkspaceKind::Intelligent,
                CenterMode::CurrentShot,
                TimelineMode::Shots,
            ),
            (
                WorkspaceKind::AssetEditing,
                CenterMode::SymbolEditor,
                TimelineMode::Symbol,
            ),
            (
                WorkspaceKind::VideoEditing,
                CenterMode::VideoPreview,
                TimelineMode::Clips,
            ),
            (
                WorkspaceKind::Effects,
                CenterMode::EffectsPreview,
                TimelineMode::Effects,
            ),
        ];
        for (kind, center, timeline) in expected {
            let layout = WorkspaceLayout::preset(kind);
            assert_eq!(layout.center, center);
            assert_eq!(layout.timeline, timeline);
        }
    }

    #[test]
    fn duplicate_panels_in_one_group_are_removed() {
        let mut layout = WorkspaceLayout::preset(WorkspaceKind::Animation);
        layout.right.groups[0] = TabGroup::new(
            &[
                PanelId::Properties,
                PanelId::Library,
                PanelId::Properties,
                PanelId::Actors,
                PanelId::Library,
            ],
            PanelId::Properties,
            DEFAULT_GROUP_SHARE,
        );
        layout.normalize();
        assert_eq!(
            layout.right.groups[0].panels,
            [PanelId::Properties, PanelId::Library, PanelId::Actors]
        );
    }

    #[test]
    fn duplicate_panels_across_docks_keep_first_occurrence() {
        let mut layout = WorkspaceLayout::preset(WorkspaceKind::Animation);
        layout.left.groups = vec![TabGroup::new(
            &[PanelId::Properties, PanelId::Layers],
            PanelId::Properties,
            DEFAULT_GROUP_SHARE,
        )];
        layout.right.groups = vec![TabGroup::new(
            &[PanelId::Properties, PanelId::Actors],
            PanelId::Properties,
            DEFAULT_GROUP_SHARE,
        )];
        layout.normalize();
        assert_eq!(
            layout.left.groups[0].panels,
            [PanelId::Properties, PanelId::Layers]
        );
        assert_eq!(layout.right.groups[0].panels, [PanelId::Actors]);
        assert_eq!(layout.right.groups[0].active, Some(PanelId::Actors));
    }

    #[test]
    fn invalid_active_falls_back_to_first_panel() {
        let mut layout = WorkspaceLayout::preset(WorkspaceKind::Animation);
        layout.right.groups[0] = TabGroup {
            panels: vec![PanelId::Library, PanelId::Actors],
            active: Some(PanelId::Properties),
            share: DEFAULT_GROUP_SHARE,
        };
        layout.normalize();
        assert_eq!(layout.right.groups[0].active, Some(PanelId::Library));

        layout.right.groups[0].active = None;
        layout.normalize();
        assert_eq!(layout.right.groups[0].active, Some(PanelId::Library));
    }

    #[test]
    fn empty_groups_are_removed() {
        let mut layout = WorkspaceLayout::preset(WorkspaceKind::Animation);
        layout.right.groups = vec![
            TabGroup::default(),
            TabGroup::new(
                &[PanelId::Properties, PanelId::Actors],
                PanelId::Actors,
                DEFAULT_GROUP_SHARE,
            ),
            TabGroup::new(&[PanelId::Properties], PanelId::Properties, 0.5),
        ];
        layout.normalize();
        assert_eq!(layout.right.groups.len(), 1);
        assert_eq!(
            layout.right.groups[0].panels,
            [PanelId::Properties, PanelId::Actors]
        );
        assert_eq!(layout.right.groups[0].active, Some(PanelId::Actors));
    }

    #[test]
    fn closing_every_optional_panel_keeps_an_empty_layout() {
        let mut layout = WorkspaceLayout::preset(WorkspaceKind::VideoEditing);
        for side in DockSide::ALL {
            layout.dock_mut(side).groups.clear();
        }
        layout.normalize();
        for side in DockSide::ALL {
            assert!(layout.dock(side).groups.is_empty());
        }
        assert_eq!(layout.kind, WorkspaceKind::VideoEditing);
        assert_eq!(layout.center, CenterMode::VideoPreview);
        assert_eq!(layout.timeline, TimelineMode::Clips);
    }

    #[test]
    fn invalid_sizes_and_shares_reset_to_defaults() {
        let mut layout = WorkspaceLayout::preset(WorkspaceKind::Animation);
        layout.left.size = f32::NAN;
        layout.right.size = f32::INFINITY;
        layout.top.size = f32::NEG_INFINITY;
        layout.bottom.size = -1.0;
        layout.right.groups[0].share = f32::NAN;
        layout.normalize();
        assert_eq!(layout.left.size, DEFAULT_LEFT_DOCK_SIZE);
        assert_eq!(layout.right.size, DEFAULT_RIGHT_DOCK_SIZE);
        assert_eq!(layout.top.size, DEFAULT_TOP_DOCK_SIZE);
        assert_eq!(layout.bottom.size, DEFAULT_BOTTOM_DOCK_SIZE);
        assert_eq!(layout.right.groups[0].share, DEFAULT_GROUP_SHARE);

        layout.left.size = 260.0;
        layout.right.size = 1e30;
        layout.right.groups[0].share = -0.5;
        layout.normalize();
        assert_eq!(layout.left.size, 260.0);
        assert_eq!(layout.right.size, DEFAULT_RIGHT_DOCK_SIZE);
        assert_eq!(layout.right.groups[0].share, DEFAULT_GROUP_SHARE);
    }

    #[test]
    fn normalize_is_idempotent() {
        let mut layout = WorkspaceLayout::preset(WorkspaceKind::Effects);
        layout.left.groups = vec![
            TabGroup::default(),
            TabGroup::new(
                &[PanelId::Properties, PanelId::Properties],
                PanelId::Properties,
                0.0,
            ),
        ];
        layout.left.groups[1].active = Some(PanelId::Actors);
        layout.right.size = f32::NAN;
        layout.normalize();
        let once = layout.clone();
        layout.normalize();
        assert_eq!(layout, once);
    }

    #[test]
    fn valid_layout_roundtrips_through_json() {
        let layout = WorkspaceLayout::preset(WorkspaceKind::VideoEditing);
        let json = serde_json::to_string(&layout).expect("serialize layout");
        let restored: WorkspaceLayout = serde_json::from_str(&json).expect("deserialize layout");
        assert_eq!(restored, layout);
    }

    #[test]
    fn unknown_panels_are_ignored_without_losing_known_panels() {
        let json = r#"{
            "version": 1,
            "kind": "animation",
            "left": {"groups": [], "size": 240.0},
            "right": {"groups": [{
                "panels": ["properties", "future_panel", "library", "actors"],
                "active": "properties",
                "share": 1.0
            }], "size": 300.0},
            "top": {"groups": [], "size": 160.0},
            "bottom": {"groups": [], "size": 220.0},
            "center": "stage",
            "timeline": "layers",
            "tools_visible": true,
            "future_field": {"ignored": true}
        }"#;
        let layout: WorkspaceLayout = serde_json::from_str(json).expect("deserialize layout");
        assert_eq!(
            layout.right.groups[0].panels,
            [PanelId::Properties, PanelId::Library, PanelId::Actors]
        );
    }

    #[test]
    fn unknown_active_falls_back_to_first_valid_panel() {
        let json = r#"{
            "kind": "intelligent",
            "right": {"groups": [{
                "panels": ["library", "actors"],
                "active": "future_panel",
                "share": 1.0
            }], "size": 300.0},
            "center": "current_shot",
            "timeline": "shots"
        }"#;
        let layout: WorkspaceLayout = serde_json::from_str(json).expect("deserialize layout");
        assert_eq!(layout.right.groups[0].active, Some(PanelId::Library));
        assert_eq!(layout.version, WORKSPACE_LAYOUT_VERSION);
    }

    #[test]
    fn reset_restores_the_workspace_defaults() {
        let mut layout = WorkspaceLayout::preset(WorkspaceKind::Intelligent);
        layout.right.groups.clear();
        layout.right.size = 500.0;
        layout.center = CenterMode::Stage;
        layout.timeline = TimelineMode::Layers;
        layout.tools_visible = false;
        layout.reset();
        assert_eq!(layout, WorkspaceLayout::preset(WorkspaceKind::Intelligent));
    }

    #[test]
    fn reset_does_not_affect_another_layout() {
        let mut first = WorkspaceLayout::preset(WorkspaceKind::Animation);
        let second = WorkspaceLayout::preset(WorkspaceKind::Animation);
        first.right.groups.clear();
        first.reset();
        assert_eq!(second, WorkspaceLayout::preset(WorkspaceKind::Animation));
    }

    #[test]
    fn fixed_chrome_sizes_match_the_design() {
        assert_eq!(TOOL_COLUMN_WIDTH, 42.0);
        assert_eq!(TOP_BAR_HEIGHT, 38.0);
        assert_eq!(DOCUMENT_BAR_HEIGHT, 32.0);
        assert_eq!(STATUS_BAR_HEIGHT, 24.0);
        assert_eq!(DEFAULT_RIGHT_DOCK_SIZE, 300.0);
        assert_eq!(DEFAULT_BOTTOM_DOCK_SIZE, 220.0);
    }

    #[test]
    fn display_labels_are_separate_from_persistent_ids() {
        for kind in WorkspaceKind::ALL {
            assert_ne!(kind.label(), kind.id());
        }
        for panel in PanelId::ALL {
            assert_ne!(panel.label(), panel.id());
        }
        assert_eq!(WorkspaceKind::Animation.label(), "动画制作");
        assert_eq!(PanelId::Properties.label(), "属性");
        assert_eq!(PanelId::Agent.label(), "Agent");
    }

    #[test]
    fn stable_english_ids_match_expectations() {
        assert_eq!(
            WorkspaceKind::ALL.map(WorkspaceKind::id),
            [
                "animation",
                "intelligent",
                "asset_editing",
                "video_editing",
                "effects"
            ]
        );
        assert_eq!(
            PanelId::ALL.map(PanelId::id),
            [
                "project",
                "layers",
                "assets",
                "actors",
                "properties",
                "library",
                "script",
                "agent",
                "voice",
                "effects",
                "parameters",
                "motion",
                "character"
            ]
        );
        for kind in WorkspaceKind::ALL {
            assert_eq!(WorkspaceKind::from_id(kind.id()), Some(kind));
        }
        for panel in PanelId::ALL {
            assert_eq!(PanelId::from_id(panel.id()), Some(panel));
        }
        assert_eq!(
            CenterMode::from_id(CenterMode::Stage.id()),
            Some(CenterMode::Stage)
        );
        assert_eq!(
            TimelineMode::from_id(TimelineMode::Symbol.id()),
            Some(TimelineMode::Symbol)
        );
        let json = serde_json::to_string(&WorkspaceLayout::preset(WorkspaceKind::Animation))
            .expect("serialize layout");
        assert!(json.contains("\"kind\":\"animation\""));
        assert!(!json.contains("动画制作"));
    }
}
