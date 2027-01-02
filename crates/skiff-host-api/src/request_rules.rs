use crate::{Capability, Request, Response};

impl Request {
    pub fn capability(&self) -> Option<Capability> {
        match self {
            Self::Hello => None,
            Self::ConnectionStatus => Some(Capability::connection_status()),
            Self::SessionInventory => Some(Capability::session_inventory()),
            Self::SessionScreen { .. } => Some(Capability::session_screen()),
            Self::TerminalAttach { .. }
            | Self::TerminalDetach { .. }
            | Self::TerminalResize { .. }
            | Self::TerminalInput { .. } => Some(Capability::session_terminal()),
            Self::SessionCreate { .. }
            | Self::SessionKill { .. }
            | Self::SessionRename { .. }
            | Self::SessionSetTheme { .. }
            | Self::SessionSeen { .. } => Some(Capability::session_lifecycle()),
            Self::GroupList | Self::GroupSave { .. } | Self::GroupDelete { .. } | Self::GroupOrder { .. } => {
                Some(Capability::session_groups())
            }
            Self::AgentList => Some(Capability::session_agents()),
            Self::ProjectList | Self::ProjectGet { .. } => Some(Capability::projects()),
            Self::ProjectsStamp => Some(Capability::projects_watch()),
            Self::GitChanges { .. } => Some(Capability::git_status()),
            Self::GitDiff { .. } => Some(Capability::git_diff()),
            Self::FileList { .. } | Self::FileRead { .. } => Some(Capability::files()),
            Self::FileReveal { .. } => Some(Capability::file_reveal()),
            Self::ProjectBackground { .. } => Some(Capability::project_assets()),
            Self::FolderHome | Self::FolderList { .. } | Self::FolderPlaces | Self::FolderCreate { .. } => Some(Capability::folders()),
            Self::DropPut { .. } => Some(Capability::drops()),
            Self::ImageRead { offset: Some(_), .. } | Self::ImageTouch { .. } => Some(Capability::image_cache_ranges()),
            Self::ImageList | Self::ImageRead { .. } | Self::ImageDelete { .. } | Self::ImagePin { .. } | Self::CacheUse => Some(Capability::image_cache()),
            Self::LedgerRows | Self::LedgerStamp | Self::LedgerResult { .. } => Some(Capability::ledger_read()),
            Self::SessionLog { .. } => Some(Capability::session_log()),
            Self::DiskStores | Self::SessionLogDays { .. } => Some(Capability::disk_use()),
            Self::SkipperRows | Self::SkipperRemove { .. } | Self::SkipperAdd { .. } => Some(Capability::skipper_cleanup()),
            Self::ScheduleList | Self::CronPreview { .. } | Self::ScheduleCall { .. } => Some(Capability::schedules()),
            Self::TaskSend { .. } | Self::TaskStart { .. } | Self::TaskStatus { .. } => Some(Capability::task_send()),
            Self::SkipperSettings => Some(Capability::skipper_settings()),
            Self::SkipperEdit { .. } => Some(Capability::skipper_config()),
            Self::SkipperFolderMove { .. } => Some(Capability::skipper_config_move()),
            Self::SkipperFileRead { .. } | Self::SkipperFileWrite { .. } | Self::SkipperFileReset { .. } => Some(Capability::skipper_file()),
            Self::SkipperOpen { .. } | Self::SkipperWatch { .. } | Self::SkipperProject { .. } => Some(Capability::skipper_run()),
            Self::SkipperWatchLog => Some(Capability::skipper_watch_log()),
            Self::SkipperFleet { .. } | Self::FleetTakeoverPreview { .. } | Self::FleetTakeover { .. } | Self::FleetRename { .. } => {
                Some(Capability::skipper_run_fleets())
            }
            Self::AgentConfig | Self::AgentEdit { .. } => Some(Capability::agent_config()),
            Self::ResolvePrograms { .. } => Some(Capability::program_paths()),
            Self::ProgramList { .. } => Some(Capability::agent_programs()),
            Self::CheckTask { .. } => Some(Capability::task_check()),
            Self::UsageRead { .. } => Some(Capability::agent_usage()),
            Self::ProjectInspect { .. }
            | Self::ProjectInit { .. }
            | Self::ProjectAdd { .. }
            | Self::ProjectEdit { .. }
            | Self::ProjectArrange { .. }
            | Self::ProjectRemove { .. } => Some(Capability::project_config()),
            Self::WorktreeAdd { .. } | Self::WorktreeRemove { .. } | Self::BranchList { .. } => {
                Some(Capability::worktrees())
            }
        }
    }
    pub fn accepts(&self, reply: &Response) -> bool {
        matches!(
            (self, reply),
            (Self::Hello, Response::Hello { .. })
                | (Self::ConnectionStatus, Response::ConnectionStatus { .. })
                | (Self::SessionScreen { .. }, Response::SessionScreen { .. })
                | (Self::SessionInventory, Response::SessionInventory { .. })
                | (
                    Self::SessionCreate { .. }
                        | Self::SessionRename { .. }
                        | Self::SessionSetTheme { .. },
                    Response::Session { .. }
                )
                | (Self::GroupList, Response::Groups { .. })
                | (Self::GroupSave { .. }, Response::Group { .. })
                | (Self::AgentList, Response::Agents { .. })
                | (Self::ProjectList, Response::Projects { .. })
                | (Self::ProjectGet { .. }, Response::Project { .. })
                | (Self::GitChanges { .. }, Response::Changes { .. })
                | (Self::GitDiff { .. }, Response::Diff { .. })
                | (Self::ProjectInspect { .. } | Self::ProjectInit { .. }, Response::Folder { .. })
                | (Self::ProjectAdd { .. }, Response::ProjectAdded { .. })
                | (
                    Self::ProjectEdit { .. }
                        | Self::ProjectArrange { .. }
                        | Self::ProjectRemove { .. },
                    Response::Revision { .. }
                )
                | (Self::WorktreeAdd { .. }, Response::Worktree { .. })
                | (Self::BranchList { .. }, Response::Branches { .. })
                | (Self::FileList { .. }, Response::Files { .. })
                | (Self::FileRead { .. }, Response::File { .. })
                | (Self::FileReveal { .. }, Response::Ok)
                | (Self::ProjectBackground { .. }, Response::Image { .. })
                | (Self::ImageList, Response::Images { .. })
                | (Self::ImageRead { .. }, Response::Image { .. })
                | (Self::CacheUse, Response::CacheUse { .. })
                | (Self::DiskStores, Response::DiskStores { .. })
                | (Self::SkipperRows, Response::SkipperRows { .. })
                | (Self::SkipperRemove { .. }, Response::SkipperRemoved { .. })
                | (Self::FolderHome | Self::FolderCreate { .. } | Self::DropPut { .. }, Response::Path { .. })
                | (Self::FolderList { .. }, Response::Folders { .. })
                | (Self::ResolvePrograms { .. }, Response::ProgramPaths { .. })
                | (Self::ProgramList { .. }, Response::Programs { .. })
                | (Self::UsageRead { .. }, Response::Usage { .. })
                | (Self::FolderPlaces, Response::Places { .. })
                | (Self::LedgerRows, Response::Ledger { .. })
                | (Self::LedgerStamp, Response::LedgerStamp { .. })
                | (Self::SessionLog { .. }, Response::SessionLog { .. })
                | (Self::ScheduleList, Response::Schedules { .. })
                | (Self::CronPreview { .. }, Response::CronPreview { .. })
                | (Self::ProjectsStamp, Response::ProjectsStamp { .. })
                | (Self::LedgerResult { .. }, Response::File { .. })
                | (Self::SkipperSettings | Self::SkipperEdit { .. } | Self::SkipperFileReset { .. }, Response::Skipper { .. })
                | (Self::SkipperFileRead { .. } | Self::SkipperFileWrite { .. }, Response::SkipperFile { .. })
                | (Self::SkipperFolderMove { .. }, Response::SkipperFolderMoved { .. })
                | (Self::SkipperOpen { .. }, Response::SkipperOpened { .. })
                | (Self::SkipperWatch { .. }, Response::Watch { .. })
                | (Self::SkipperWatchLog, Response::File { .. })
                | (Self::SkipperProject { .. } | Self::SkipperFleet { .. }, Response::Session { .. })
                | (Self::TaskSend { .. } | Self::TaskStart { .. } | Self::TaskStatus { .. }, Response::TaskOp { .. })
                | (Self::FleetTakeoverPreview { .. } | Self::FleetTakeover { .. }, Response::FleetTakeover { .. })
                | (Self::AgentConfig | Self::AgentEdit { .. }, Response::AgentConfig { .. })
        ) || (!matches!(
            self,
            Self::Hello
                | Self::ConnectionStatus
                | Self::SessionScreen { .. }
                | Self::SessionInventory
                | Self::SessionCreate { .. }
                | Self::SessionRename { .. }
                | Self::SessionSetTheme { .. }
                | Self::GroupList
                | Self::GroupSave { .. }
                | Self::AgentList
                | Self::ProjectList
                | Self::ProjectGet { .. }
                | Self::GitChanges { .. }
                | Self::GitDiff { .. }
                | Self::ProjectInspect { .. }
                | Self::ProjectInit { .. }
                | Self::ProjectAdd { .. }
                | Self::ProjectEdit { .. }
                | Self::ProjectArrange { .. }
                | Self::ProjectRemove { .. }
                | Self::WorktreeAdd { .. }
                | Self::BranchList { .. }
                | Self::FileList { .. }
                | Self::FileRead { .. }
                | Self::FileReveal { .. }
                | Self::ProjectBackground { .. }
                | Self::FolderHome
                | Self::FolderList { .. }
                | Self::ResolvePrograms { .. }
                | Self::ProgramList { .. }
                | Self::UsageRead { .. }
                | Self::FolderPlaces
                | Self::FolderCreate { .. }
                | Self::DropPut { .. }
                | Self::ImageList
                | Self::ImageRead { .. }
                | Self::CacheUse
                | Self::DiskStores
                | Self::SkipperRows
                | Self::SkipperRemove { .. }
                | Self::LedgerRows
                | Self::LedgerStamp
                | Self::SessionLog { .. }
                | Self::ScheduleList
                | Self::CronPreview { .. }
                | Self::ProjectsStamp
                | Self::LedgerResult { .. }
                | Self::SkipperSettings
                | Self::SkipperEdit { .. }
                | Self::SkipperFileRead { .. }
                | Self::SkipperFileWrite { .. }
                | Self::SkipperFileReset { .. }
                | Self::SkipperFolderMove { .. }
                | Self::SkipperWatch { .. }
                | Self::SkipperWatchLog
                | Self::SkipperProject { .. }
                | Self::SkipperFleet { .. }
                | Self::TaskSend { .. }
                | Self::TaskStart { .. }
                | Self::TaskStatus { .. }
                | Self::FleetTakeoverPreview { .. }
                | Self::FleetTakeover { .. }
                | Self::AgentConfig
                | Self::AgentEdit { .. }
        ) && matches!(reply, Response::Ok))
    }
}
