use crate::chat::{self, ChatStore, ChatTurn, ContextPin, ContextPreference, TurnStatus};
use crate::theme;
use crate::workflow::{WorkflowCompletion, WorkflowOutcome, WorkflowStore};
use aa_agent_api::{ContextScope, GenerationStage, client::ClientError};
use anyhow::{Context, Result, bail, ensure};
use eframe::egui::{
    self as e, Align, Align2, Color32 as C, Key, KeyboardShortcut, Layout, Modifiers,
    RichText as R, ScrollArea, TextEdit, Ui, ViewportCommand, vec2,
};
use screenplay_core::document::next_id;
use screenplay_core::workflow as wf;
use screenplay_core::*;
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

mod agent;
mod capture;
mod characters;
mod creation;
mod dialogs;
mod document;
mod handoff;
mod index_progress;
mod navigation;
mod progress;
mod review;
mod scenes;
mod shell;
mod story;
mod source_jobs;
mod source_library;
mod source_library_view;
mod serial_view;
mod source_summary_jobs;
mod source_verify;
#[cfg(feature = "smoke-index")]
mod smoke_index;
#[cfg(test)]
mod tests;
mod widgets;
mod workflow_control;

use characters::{character_view, relation_view};
use dialogs::{document_format, document_version};
use scenes::{episode_view, scene_view};
use story::{input_view, source_view, story_view, world_view};
use widgets::{
    central_header, edit_multi, edit_single, field_label, heading, origin_badge, prop, row_button,
    section, text_edit,
};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Selection {
    Input,
    Story,
    World,
    Character(String),
    Relation(String),
    Source(String),
    Episode(String),
    Scene(String),
}

#[derive(Clone)]
enum PendingAction {
    Close,
    New,
    Open(PathBuf),
}

struct Confirm {
    action: PendingAction,
}

struct NewScript {
    title: String,
    kind: InputKind,
    brief: String,
    source_path: Option<PathBuf>,
    source_fingerprint: Option<FileFingerprint>,
    constraints: String,
    style: String,
    target_episodes: u32,
    target_scenes: u32,
    audience: String,
    error: Option<String>,
}

impl Default for NewScript {
    fn default() -> Self {
        Self {
            title: "未命名剧本".into(),
            kind: InputKind::Idea,
            brief: String::new(),
            source_path: None,
            source_fingerprint: None,
            constraints: String::new(),
            style: String::new(),
            target_episodes: 0,
            target_scenes: 0,
            audience: String::new(),
            error: None,
        }
    }
}

enum LeftAction {
    Select(Selection),
    AddCharacter,
    AddEpisode,
    AddRelation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeftTab {
    Editor,
    Properties,
    Review,
    Library,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AgentMode {
    Chat,
    Create,
}

enum WorkflowConfirm {
    Start { scope: String, model: String },
    AcceptWarnings { scene_id: String, warnings: usize },
    AcknowledgeConflicts { stage: ConflictStage, count: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConflictStage {
    Outline,
    Plan,
}

#[derive(Clone, Debug)]
enum WorkflowUiAction {
    Start,
    ConfirmOutline,
    ConfirmPlan,
    Accept,
    RegenerateScene,
    ReviewAgain,
    RegenerateOutline,
    RegeneratePlan,
    Pause,
    Stop,
    Resume,
    Retry,
    ViewInput,
    ViewOutline,
    ViewPlan,
    ViewReview,
    EditTarget,
}

pub struct ScreenplayApp {
    session: Option<ScriptSession>,
    dirty: bool,
    selection: Selection,
    project_hint: Option<PathBuf>,
    handoff: handoff::Handoff,
    status: String,
    startup_error: Option<String>,
    new_dialog: Option<NewScript>,
    confirm: Option<Confirm>,
    error: Option<String>,
    show_nav: bool,
    left_tab: LeftTab,
    agent_mode: AgentMode,
    chats: ChatStore,
    workflow: WorkflowStore,
    workflow_notice: Option<String>,
    workflow_confirm: Option<WorkflowConfirm>,
    serial_ui: serial_view::Panel,
    library: source_jobs::SourceLibraryState,
    create_settings_open: bool,
    selected_text: Option<String>,
    selected_text_chars: usize,
    selected_text_truncated: bool,
    doc_epoch: u64,
    ime_composing: bool,
    chat_send_requested: bool,
    chat_retry: Option<u64>,
    #[cfg(feature = "smoke-chat")]
    smoke_ask: Option<String>,
    #[cfg(feature = "smoke-chat")]
    smoke_stop_after_ms: Option<u64>,
    #[cfg(feature = "smoke-chat")]
    smoke_after_stop: Option<String>,
    #[cfg(feature = "smoke-chat")]
    smoke_switch_after_ms: Option<u64>,
    #[cfg(feature = "smoke-chat")]
    smoke_switch_to: Option<PathBuf>,
    #[cfg(feature = "smoke-chat")]
    smoke_started: bool,
    #[cfg(feature = "smoke-chat")]
    smoke_started_at: Option<std::time::Instant>,
    #[cfg(feature = "smoke-chat")]
    smoke_stop_requested: bool,
    #[cfg(feature = "smoke-chat")]
    smoke_after_stop_sent: bool,
    #[cfg(feature = "smoke-chat")]
    smoke_switch_done: bool,
    #[cfg(feature = "smoke-workflow")]
    smoke_workflow_resume: bool,
    #[cfg(feature = "smoke-workflow")]
    smoke_workflow_resumed: bool,
    #[cfg(feature = "smoke-workflow")]
    smoke_workflow_start: bool,
    #[cfg(feature = "smoke-workflow")]
    smoke_workflow_started: bool,
    #[cfg(feature = "smoke-workflow")]
    smoke_workflow_auto_confirm: bool,
    about_open: bool,
    shortcuts_open: bool,
    force_close: bool,
    window_title: String,
    smoke_view: Option<String>,
    capture_path: Option<PathBuf>,
    capture_frame: u64,
    capture_requested: bool,
    capture_done: Arc<AtomicBool>,
    capture_exit: bool,
    capture_when: Option<String>,
    capture_wait_complete: bool,
    #[cfg(feature = "smoke-index")]
    smoke_index_auto: Vec<String>,
    #[cfg(feature = "smoke-index")]
    smoke_index_auto_confirm: bool,
    #[cfg(feature = "smoke-index")]
    smoke_index_local_triggered: bool,
    #[cfg(feature = "smoke-index")]
    smoke_index_material_triggered: bool,
    #[cfg(feature = "smoke-index")]
    smoke_index_evidence_selected: bool,
    #[cfg(feature = "smoke-index")]
    smoke_index_view: Option<String>,
    #[cfg(feature = "smoke-index")]
    smoke_index_wait_idle: bool,
    #[cfg(feature = "smoke-index")]
    smoke_index_auto_pause: Option<String>,
    #[cfg(feature = "smoke-index")]
    smoke_index_auto_cancel: Option<String>,
    #[cfg(feature = "smoke-index")]
    smoke_index_pause_applied: bool,
    #[cfg(feature = "smoke-index")]
    smoke_index_cancel_applied: bool,
    #[cfg(feature = "smoke-index")]
    smoke_index_resume_at: Option<std::time::Instant>,
}

impl ScreenplayApp {
    pub fn new(cli: crate::Cli, context: e::Context) -> Self {
        let smoke_view = std::env::var("ANIMATION_AGENT_SCREENPLAY_SMOKE").ok();
        let capture_path =
            std::env::var_os("ANIMATION_AGENT_SCREENPLAY_CAPTURE").map(PathBuf::from);
        let capture_frame = std::env::var("ANIMATION_AGENT_SCREENPLAY_CAPTURE_FRAME")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(30);
        let capture_exit = std::env::var_os("ANIMATION_AGENT_SCREENPLAY_CAPTURE_EXIT").is_some();
        let mut app = Self {
            session: None,
            dirty: false,
            selection: Selection::Story,
            project_hint: cli.project,
            handoff: Default::default(),
            status: "就绪".into(),
            startup_error: None,
            new_dialog: None,
            confirm: None,
            error: None,
            show_nav: true,
            left_tab: LeftTab::Editor,
            agent_mode: AgentMode::Chat,
            chats: ChatStore::new(context.clone()),
            workflow: WorkflowStore::new(context),
            workflow_notice: None,
            workflow_confirm: None,
            serial_ui: Default::default(),
            library: source_jobs::SourceLibraryState::new(),
            create_settings_open: false,
            selected_text: None,
            selected_text_chars: 0,
            selected_text_truncated: false,
            doc_epoch: 0,
            ime_composing: false,
            chat_send_requested: false,
            chat_retry: None,
            #[cfg(feature = "smoke-chat")]
            smoke_ask: std::env::var("ANIMATION_AGENT_SCREENPLAY_ASK")
                .ok()
                .filter(|question| !question.trim().is_empty()),
            #[cfg(feature = "smoke-chat")]
            smoke_stop_after_ms: std::env::var("ANIMATION_AGENT_SCREENPLAY_STOP_AFTER_MS")
                .ok()
                .and_then(|value| value.parse().ok()),
            #[cfg(feature = "smoke-chat")]
            smoke_after_stop: std::env::var("ANIMATION_AGENT_SCREENPLAY_ASK_AFTER_STOP")
                .ok()
                .filter(|question| !question.trim().is_empty()),
            #[cfg(feature = "smoke-chat")]
            smoke_switch_after_ms: std::env::var("ANIMATION_AGENT_SCREENPLAY_SWITCH_AFTER_MS")
                .ok()
                .and_then(|value| value.parse().ok()),
            #[cfg(feature = "smoke-chat")]
            smoke_switch_to: std::env::var_os("ANIMATION_AGENT_SCREENPLAY_SWITCH_TO")
                .map(PathBuf::from),
            #[cfg(feature = "smoke-chat")]
            smoke_started: false,
            #[cfg(feature = "smoke-chat")]
            smoke_started_at: None,
            #[cfg(feature = "smoke-chat")]
            smoke_stop_requested: false,
            #[cfg(feature = "smoke-chat")]
            smoke_after_stop_sent: false,
            #[cfg(feature = "smoke-chat")]
            smoke_switch_done: false,
            #[cfg(feature = "smoke-workflow")]
            smoke_workflow_resume: std::env::var("ANIMATION_AGENT_SCREENPLAY_WORKFLOW_RESUME")
                .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true")),
            #[cfg(feature = "smoke-workflow")]
            smoke_workflow_resumed: false,
            #[cfg(feature = "smoke-workflow")]
            smoke_workflow_start: std::env::var("ANIMATION_AGENT_SCREENPLAY_WORKFLOW_START")
                .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true")),
            #[cfg(feature = "smoke-workflow")]
            smoke_workflow_started: false,
            #[cfg(feature = "smoke-workflow")]
            smoke_workflow_auto_confirm: std::env::var(
                "ANIMATION_AGENT_SCREENPLAY_WORKFLOW_AUTO_CONFIRM",
            )
            .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true")),
            about_open: false,
            shortcuts_open: false,
            force_close: false,
            window_title: String::new(),
            smoke_view,
            capture_path,
            capture_frame,
            capture_requested: false,
            capture_done: Arc::new(AtomicBool::new(false)),
            capture_exit,
            capture_when: std::env::var("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WHEN").ok(),
            capture_wait_complete: std::env::var("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_COMPLETE")
                .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true")),
            #[cfg(feature = "smoke-index")]
            smoke_index_auto: std::env::var("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO")
                .unwrap_or_default()
                .split(',')
                .map(|value| value.trim().to_ascii_lowercase())
                .filter(|value| !value.is_empty())
                .collect(),
            #[cfg(feature = "smoke-index")]
            smoke_index_auto_confirm: std::env::var("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM")
                .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true")),
            #[cfg(feature = "smoke-index")]
            smoke_index_local_triggered: false,
            #[cfg(feature = "smoke-index")]
            smoke_index_material_triggered: false,
            #[cfg(feature = "smoke-index")]
            smoke_index_evidence_selected: false,
            #[cfg(feature = "smoke-index")]
            smoke_index_view: None,
            #[cfg(feature = "smoke-index")]
            smoke_index_wait_idle: std::env::var("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE")
                .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true")),
            #[cfg(feature = "smoke-index")]
            smoke_index_auto_pause: std::env::var("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_PAUSE").ok(),
            #[cfg(feature = "smoke-index")]
            smoke_index_auto_cancel: std::env::var("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CANCEL").ok(),
            #[cfg(feature = "smoke-index")]
            smoke_index_pause_applied: false,
            #[cfg(feature = "smoke-index")]
            smoke_index_cancel_applied: false,
            #[cfg(feature = "smoke-index")]
            smoke_index_resume_at: None,
        };
        if let Some(path) = cli.open {
            app.open_path(&path);
        } else {
            app.new_dialog = Some(NewScript::default());
        }
        app.apply_smoke_view();
        if std::env::var_os("ANIMATION_AGENT_SCREENPLAY_HIDE_NAV").is_some() {
            app.show_nav = false;
        }
        if std::env::var("ANIMATION_AGENT_SCREENPLAY_LEFT_TAB").is_ok_and(|tab| tab == "properties")
        {
            app.left_tab = LeftTab::Properties;
        }
        #[cfg(feature = "smoke-workflow")]
        {
            if std::env::var("ANIMATION_AGENT_SCREENPLAY_AGENT_MODE")
                .is_ok_and(|value| value == "create")
            {
                app.agent_mode = AgentMode::Create;
            }
            if std::env::var("ANIMATION_AGENT_SCREENPLAY_LEFT_TAB").is_ok_and(|tab| tab == "review")
            {
                app.left_tab = LeftTab::Review;
            }
            if let Ok(scene_id) = std::env::var("ANIMATION_AGENT_SCREENPLAY_SELECT_SCENE")
                && app
                    .session
                    .as_ref()
                    .is_some_and(|session| session.document().scene(&scene_id).is_some())
            {
                app.selection = Selection::Scene(scene_id);
            }
        }
        app
    }
}

impl eframe::App for ScreenplayApp {
    fn clear_color(&self, _visuals: &e::Visuals) -> [f32; 4] {
        theme::CHROME.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.sync_chat_document(ui.ctx());
        self.refresh_chat(ui.ctx());
        self.sync_workflow_document(ui.ctx());
        self.poll_source_library(ui.ctx());
        self.handle_close(ui.ctx());
        self.handle_shortcuts(ui.ctx());
        self.update_window_title(ui.ctx());
        e::Panel::top("screenplay-menu")
            .exact_size(30.)
            .frame(theme::frame(theme::CHROME, 8, 2))
            .show(ui, |ui| self.menu_bar(ui));
        e::Panel::bottom("screenplay-status")
            .exact_size(26.)
            .frame(theme::status_frame())
            .show(ui, |ui| self.status_bar(ui));
        let available_width = ui.available_width();
        let default_agent = (available_width * 0.33).clamp(300., 520.);
        let max_agent = (available_width - 560.).max(300.);
        e::Panel::right("screenplay-agent")
            .resizable(true)
            .default_size(default_agent)
            .min_size(280.)
            .max_size(max_agent)
            .frame(theme::side_frame())
            .show(ui, |ui| self.agent_panel(ui));
        e::CentralPanel::default()
            .frame(theme::central_frame())
            .show(ui, |ui| self.workspace(ui));
        self.show_dialogs(ui.ctx());
        self.capture_text_selection(ui.ctx());
        #[cfg(feature = "smoke-chat")]
        self.smoke_chat(ui.ctx());
        #[cfg(feature = "smoke-workflow")]
        self.smoke_workflow(ui.ctx());
        #[cfg(feature = "smoke-index")]
        self.smoke_index(ui.ctx());
        self.handle_chat_send(ui.ctx());
        self.capture(ui.ctx());
    }
}
