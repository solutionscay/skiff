//! Settings › Task types.
use gpui::{AnyElement, Context, Window};

use crate::Workspace;

/// What the page keeps while Settings is open.
#[derive(Default)]
pub struct State {}

impl Workspace {
    /// The page reads its data. `shown`: it is the page on screen.
    pub fn open_tasks(&mut self, _shown: bool, _cx: &mut Context<Self>) {}

    /// A field of the page gave up the keys with `text`.
    pub fn commit_tasks(&mut self, _key: &str, _text: &str, _cx: &mut Context<Self>) {}

    /// A pick in one of the page's pickers.
    pub fn pick_tasks(&mut self, _key: &str, _value: &str, _cx: &mut Context<Self>) {}

    /// The count on the page's tab.
    pub fn count_tasks(&self) -> String {
        String::new()
    }

    /// The page: its head, then its rows.
    pub fn page_tasks(&self, _window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        vec![self.set_head("Task types", Vec::new(), cx)]
    }
}
