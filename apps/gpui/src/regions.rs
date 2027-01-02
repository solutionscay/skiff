//! The three regions of the window, left to right: the list (the tree or the
//! Skippers list), the main area (the panes, or the peek over them) and the
//! Ledger panel. Ctrl+Shift+Left and Right move to the pane on that side,
//! and from the last pane on that side move one region. They stop at each
//! edge. F6 and Shift+F6 cycle. A region that is not on screen is skipped.
use crate::side::groups::ROW as SKIPPER_GROUP;
use crate::{Keys, Workspace};
use gpui::Window;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Region {
    List,
    Main,
    Sidebar,
}

const ORDER: [Region; 3] = [Region::List, Region::Main, Region::Sidebar];

/// The region after `from` in the direction, among the present ones.
/// `wrap`: F6 goes round; the arrows stop at the edge.
pub(crate) fn next_region(
    from: Region,
    forward: bool,
    wrap: bool,
    present: impl Fn(Region) -> bool,
) -> Option<Region> {
    let at = ORDER.iter().position(|r| *r == from)?;
    let n = ORDER.len();
    (1..n)
        .map(|step| {
            if forward {
                at + step
            } else {
                at + n - step
            }
        })
        .filter(|i| wrap || (forward && *i < n) || (!forward && *i >= n))
        .map(|i| ORDER[i % n])
        .find(|r| present(*r))
}

/// Where Ctrl+Shift+Left or Right goes from the main area.
#[derive(PartialEq, Debug)]
pub(crate) enum Step<T> {
    /// The pane on that side of the focused pane.
    Pane(T),
    Region(Region),
}

/// The arrows: the pane `beside` the focused one first, else the next
/// present region, stopping at the edge.
pub(crate) fn arrow_step<T>(
    from: Region,
    right: bool,
    beside: Option<T>,
    present: impl Fn(Region) -> bool,
) -> Option<Step<T>> {
    match beside.filter(|_| from == Region::Main) {
        Some(pane) => Some(Step::Pane(pane)),
        None => next_region(from, right, false, present).map(Step::Region),
    }
}

impl Workspace {
    pub(crate) fn region_now(&self) -> Region {
        match self.keys {
            Keys::Tree => Region::List,
            Keys::Ledger => Region::Sidebar,
            _ => Region::Main,
        }
    }

    fn region_present(&self, r: Region) -> bool {
        match r {
            // Focus mode and maximize hide the list.
            Region::List => !self.modes_on() && !self.hosts.navigation.is_empty(),
            Region::Main => {
                self.peek_on()
                    || self.active_index().is_some()
                    || self.current_skipper_group().is_some()
            }
            Region::Sidebar => self.ledger_shown(),
        }
    }

    /// Ctrl+Shift+Left and Right: the pane on that side of the focused pane,
    /// else one region. In the list, Left first goes up to the project row
    /// or the Skipper group head.
    pub(crate) fn region_move(&mut self, right: bool, window: &Window) {
        if self.hosts.down {
            return;
        }
        let from = self.region_now();
        let side = if right { "right" } else { "left" };
        let beside = (from == Region::Main && !self.peek_on())
            .then(|| self.pane_beside(side, window))
            .flatten();
        if from == Region::List && !right {
            return self.list_up();
        }
        match arrow_step(from, right, beside, |r| self.region_present(r)) {
            Some(Step::Pane(id)) => self.focus_pane_key(&id),
            Some(Step::Region(to)) => self.region_enter(to, from, !right),
            None => {}
        }
    }

    /// F6 and Shift+F6: the next or previous region, round.
    pub(crate) fn region_cycle(&mut self, back: bool) {
        if self.hosts.down {
            return;
        }
        let from = self.region_now();
        if let Some(to) = next_region(from, !back, true, |r| self.region_present(r)) {
            self.region_enter(to, from, false);
        }
    }

    /// `project`: Left from the main area lands on the project row or the
    /// Skipper group head; F6 lands on the current row.
    fn region_enter(&mut self, to: Region, from: Region, project: bool) {
        self.kbd = true;
        if from == Region::Sidebar {
            self.ledger_leave();
            if to == Region::Main && self.region_now() == Region::Main {
                return;
            }
        }
        match to {
            Region::List => self.list_enter(project),
            Region::Main => self.main_enter(),
            Region::Sidebar => self.ledger_enter(),
        }
    }

    /// The panes or the peek on screen take the keys. The pane keeps its place.
    fn main_enter(&mut self) {
        if self.peek_on() {
            self.keys = Keys::Peek;
        } else if let Some(id) = self.current_skipper_group().map(str::to_owned) {
            self.land_skipper_group(&id, true);
        } else if self.active_index().is_some() {
            self.resume_session_row();
            self.keys = Keys::Terminal;
        }
    }

    /// The list takes the keys at the project row or the group head, else at
    /// the row of the pane on screen, else at the current row. The panes stay.
    fn list_enter(&mut self, project: bool) {
        if project && self.list_project_row() {
            return;
        }
        if self.skippers_view
            && let Some(i) = self.list_index()
        {
            self.current = Some(self.hosts.navigation[i].1.clone());
            self.reveal_skipper(i);
        } else if let Some(id) = self.active.clone().filter(|_| project && !self.skippers_view)
            && self.rows.borrow().contains(&format!("session:{id}"))
        {
            self.current = Some(format!("session:{id}"));
        } else if self.current.is_none() {
            self.current = self.rows.borrow().first().cloned();
        }
        if self.current.is_some() {
            self.keys = Keys::Tree;
        }
    }

    /// Ctrl+Shift+Left inside the list: from a session row to its project
    /// row or Skipper group head. Nothing at a project row or a head.
    fn list_up(&mut self) {
        let on_session = self
            .current
            .as_deref()
            .is_some_and(|row| row.starts_with("session:"));
        if on_session {
            self.list_project_row();
        }
    }

    /// The keys go to the project row of the current session, or to its
    /// Skipper group head. False: the row has none.
    fn list_project_row(&mut self) -> bool {
        if self.skippers_view {
            let Some(group) = self
                .active_skipper_owner()
                .and_then(|id| self.skipper_member_group(id))
            else {
                return false;
            };
            let head = format!("{SKIPPER_GROUP}{}", group.id);
            let Some(i) = self.navigation_index(&head) else {
                return false;
            };
            self.current = Some(head);
            self.keys = Keys::Tree;
            self.reveal_skipper(i);
            return true;
        }
        let Some(pi) = self.current_project() else {
            return false;
        };
        let key = format!("project:{}", self.projects[pi].name);
        if !self.rows.borrow().contains(&key) {
            return false;
        }
        self.selected_project = Some(self.projects[pi].name.clone());
        self.current = Some(key);
        self.keys = Keys::Tree;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_stop_at_each_edge_and_skip_absent_regions() {
        let all = |_| true;
        let none = None::<&str>;
        let region = |r| Some(Step::Region(r));
        assert_eq!(arrow_step(Region::List, true, none, all), region(Region::Main));
        assert_eq!(arrow_step(Region::Main, true, none, all), region(Region::Sidebar));
        assert_eq!(arrow_step(Region::Sidebar, true, none, all), None);
        assert_eq!(arrow_step(Region::List, false, none, all), None);
        let no_main = |r| r != Region::Main;
        assert_eq!(arrow_step(Region::List, true, none, no_main), region(Region::Sidebar));
        assert_eq!(arrow_step(Region::Sidebar, false, none, no_main), region(Region::List));
        // F6 goes round.
        assert_eq!(next_region(Region::Sidebar, true, true, all), Some(Region::List));
        assert_eq!(next_region(Region::List, false, true, all), Some(Region::Sidebar));
        let only_main = |r| r == Region::Main;
        assert_eq!(next_region(Region::Main, true, true, only_main), None);
    }

    #[test]
    fn right_goes_to_the_pane_on_the_right_before_the_sidebar() {
        let all = |_| true;
        // A Skipper with its child split to the right: the child first.
        assert_eq!(arrow_step(Region::Main, true, Some("child"), all), Some(Step::Pane("child")));
        // From the rightmost pane: the sidebar.
        assert_eq!(arrow_step(Region::Main, true, None::<&str>, all), Some(Step::Region(Region::Sidebar)));
        // Left mirrors it: the pane to the left, then the list.
        assert_eq!(arrow_step(Region::Main, false, Some("skipper"), all), Some(Step::Pane("skipper")));
        assert_eq!(arrow_step(Region::Main, false, None::<&str>, all), Some(Step::Region(Region::List)));
        // Only the main area has panes.
        assert_eq!(arrow_step(Region::Sidebar, false, Some("pane"), all), Some(Step::Region(Region::Main)));
    }
}
