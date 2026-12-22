//! Native dialogs work before eframe initializes, including on graphics startup failure.
use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};

pub fn error(title: &str, description: impl Into<String>) {
    MessageDialog::new()
        .set_title(title)
        .set_description(description)
        .set_level(MessageLevel::Error)
        .show();
}

pub(crate) fn confirm(title: &str, description: impl Into<String>) -> bool {
    MessageDialog::new()
        .set_title(title)
        .set_description(description)
        .set_level(MessageLevel::Warning)
        .set_buttons(MessageButtons::OkCancel)
        .show() == MessageDialogResult::Ok
}
