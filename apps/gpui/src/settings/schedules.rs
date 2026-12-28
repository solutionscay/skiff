//! Settings › Schedules.
use gpui::{AnyElement, Context, Window};

use crate::Workspace;

/// What the page keeps while Settings is open.
#[derive(Default)]
pub struct State {}

impl Workspace {
    /// The page reads its data. `shown`: it is the page on screen.
    pub fn open_schedules(&mut self, _shown: bool, _cx: &mut Context<Self>) {}

    /// A field of the page gave up the keys with `text`.
    pub fn commit_schedules(&mut self, _key: &str, _text: &str, _cx: &mut Context<Self>) {}

    /// A pick in one of the page's pickers.
    pub fn pick_schedules(&mut self, _key: &str, _value: &str, _cx: &mut Context<Self>) {}

    /// The count on the page's tab.
    pub fn count_schedules(&self) -> String {
        String::new()
    }

    /// The page: its head, then its rows.
    pub fn page_schedules(&self, _window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        vec![self.set_head("Schedules", Vec::new(), cx)]
    }
}
