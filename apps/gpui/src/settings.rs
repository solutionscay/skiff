//! Settings, over the side panel and the terminal.
use gpui::{AnyElement, Context, Window};

use crate::Workspace;

/// The open Settings screen.
pub struct Settings {}

impl Workspace {
    pub fn open_settings(&mut self) {
        self.settings = Some(Settings {});
    }

    pub fn settings_view(&self, _: &Window, _: &Context<Self>) -> Option<AnyElement> {
        self.settings.as_ref()?;
        None
    }
}
