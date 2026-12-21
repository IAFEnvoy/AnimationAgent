use super::agent::chat_send_on_enter;
use super::*;

#[test]
fn failed_open_preserves_unsaved_document() {
    let mut app = ScreenplayApp::new(crate::Cli::default(), e::Context::default());
    app.session = Some(ScriptSession::new(Aascript::new("原稿", InputKind::Idea)));
    app.dirty = true;
    app.after_unsaved(PendingAction::Open(PathBuf::from("invalid.txt")));
    assert!(app.error.is_some() && app.dirty && app.session.is_some());
}

#[test]
fn chat_enter_only_sends_in_focused_input_and_never_during_ime() {
    let ready = |focused, enter, shift, ime_event, ime_composing| {
        chat_send_on_enter(
            focused,
            enter,
            shift,
            ime_event,
            ime_composing,
            true,
            false,
            true,
        )
    };
    assert!(ready(true, true, false, false, false));
    assert!(!ready(false, true, false, false, false));
    assert!(!ready(true, true, true, false, false));
    assert!(!ready(true, true, false, true, false));
    assert!(!ready(true, true, false, false, true));
    assert!(!chat_send_on_enter(
        true, true, false, false, false, false, false, true
    ));
    assert!(!chat_send_on_enter(
        true, true, false, false, false, true, true, true
    ));
    assert!(!chat_send_on_enter(
        true, true, false, false, false, true, false, false
    ));
}
