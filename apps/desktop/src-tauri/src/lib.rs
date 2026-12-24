//! The desktop app is a client of `skiffd`. It owns no PTY.

mod badge;
mod cli_path;
mod clipboard;
mod connection;
mod routes;
mod commands;
mod config;
mod copies;
mod diagnostics;
mod disk;
mod drops;
mod host_files;
mod hosts;
mod input;
mod ledger;
mod schedules;
mod notify;
mod projects_watch;
mod quit;
mod reload;
mod skiff_agent;
mod streaming;
mod updater;
mod workspace_file;
mod native_menu;
mod open_apps;
#[cfg(target_os = "linux")]
mod header_bar;
#[cfg(target_os = "macos")]
mod glass;
#[cfg(target_os = "linux")]
mod pinch;


use tauri::{Emitter, Manager};

/// The renderer switch Skiff sets for its own webview. Sessions must not
/// inherit it: it slows every WebKitGTK app started from a Skiff shell.
pub(crate) const WEBKIT_DMABUF_VAR: &str = "WEBKIT_DISABLE_DMABUF_RENDERER";

/// True when Skiff set `WEBKIT_DMABUF_VAR` itself, not the user.
pub(crate) static SET_WEBKIT_DMABUF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// WebKitGTK paints a blank window on NVIDIA under Wayland when it renders
/// through DMA-BUF. Turn that path off there, unless the user chose
/// otherwise. X11, Intel and AMD keep it: it is the faster path.
#[cfg(target_os = "linux")]
fn disable_dmabuf_where_broken() {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some()
        && std::env::var("GDK_BACKEND").map_or(true, |b| !b.starts_with("x11"));
    if std::env::var_os(WEBKIT_DMABUF_VAR).is_none()
        && wayland
        && std::path::Path::new("/proc/driver/nvidia").exists()
    {
        std::env::set_var(WEBKIT_DMABUF_VAR, "1");
        SET_WEBKIT_DMABUF.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Commands that read or change this Mac's host-owned data or processes:
/// `git init`, local openers, the watch
/// log, the resume list, and daemon lifecycle. While a remote Host is
/// selected they are refused here, in one place, so a page bug cannot show
/// this Mac's data under a remote Host's name. M4–M6 move them behind Host APIs.
const LOCAL_ONLY: &[&str] = &[
    "init_repository", "skipper_avatars", "set_skipper_avatar", "set_skipper_avatar_color",
    "open_diff", "preview_file", "open_file", "open_ledger_result", "reveal_file", "open_path", "disk_open", "disk_reveal",
    "list_agent_sessions", "config_path", "open_config", "install_cli", "restart_daemon", "reload_daemon", "update_daemon",
];

/// Why a [`LOCAL_ONLY`] command was refused.
pub(crate) const LOCAL_ONLY_REFUSED: &str =
    "Not available on a remote Host yet. It reads projects, files, the ledger or Skipper on this computer.";

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    disable_dmabuf_where_broken();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .manage(routes::Routes::default())
        // The window starts hidden: GTK takes a header bar only before it shows.
        .setup(|app| {
            app.state::<routes::Routes>().start(app.handle().clone());
            // Copies of Host files left by an app that did not quit cleanly.
            std::thread::spawn(copies::sweep);
            // Endpoint-local lifecycle: a remote Host's CLI is its own.
            if let Some(local) = app.state::<crate::routes::Routes>().selected().selection().process_control() {
                std::thread::spawn(move || cli_path::sync(&local));
            }
            // This computer's agent folder and its image cache, Skipper on
            // or off, then the cache's age from Disk use.
            std::thread::spawn(|| {
                skiff_agent::make_folder();
                disk::auto_flush();
            });
            // The ledger's auto prune, at most once a day: off by default.
            std::thread::spawn(disk::auto_prune);
            // This Mac's Skipper skill. A remote Host syncs its own copy in
            // skiff-host when that service starts.
            let handle = app.handle().clone();
            std::thread::spawn(move || skiff_agent::sync(&handle.state::<crate::routes::Routes>().selected()));

            notify::install(app.handle());
            // Edits to the Host's projects.toml from outside the app.

            hosts::watch(app.handle().clone());
            let Some(window) = app.get_webview_window("main") else { return Ok(()) };
            #[cfg(target_os = "linux")]
            if header_bar::wanted() {
                header_bar::install(app.handle(), &window)?;
            }
            #[cfg(target_os = "linux")]
            pinch::install(&window)?;
            window.show()?;
            Ok(())
        })
        .on_menu_event(|app, event| {
            let _ = app.emit("skiff:menu", event.id().as_ref());
        })
        .invoke_handler(local_only(tauri::generate_handler![
            routes::host_route,
            native_menu::set_menu,
            quit::quit_app,
            notify::notify_show,
            notify::notify_remove,
            badge::set_waiting_badge,
            updater::update_off,
            updater::relaunch_app,
            native_menu::menu_layout,
            native_menu::set_menu_layout,
            native_menu::set_window_dark,
            clipboard::clipboard_write,
            clipboard::clipboard_read,
            drops::drop_files,
            drops::clipboard_image,
            drops::images,
            drops::image_thumb,
            drops::image_insert,
            drops::image_pin,
            drops::image_delete,
            drops::open_image,
            drops::agent_cache_flags,
            connection::daemon_status,
            connection::peek_owner,
            connection::host_capabilities,
            hosts::list_hosts,
            hosts::add_host,
            hosts::edit_host,
            hosts::rename_host,
            hosts::remove_host,
            hosts::uninstall_preview,
            hosts::ssh_aliases,
            hosts::resolve_ssh,
            hosts::check_host,
            hosts::host_key_scan,
            hosts::host_key_trust,
            hosts::make_key,
            hosts::unlock_key,
            hosts::show_public_key,
            hosts::install_key,
            hosts::fix_permissions,
            hosts::install_skiff,
            hosts::start_skiff,
            hosts::turn_on_linger,
            hosts::update_skiff,
            hosts::cancel_install,
            hosts::set_host_auto_update,
            hosts::host_routes,
            hosts::connect_host,
            hosts::disconnect_host,
            hosts::remember_hosts,
            hosts::set_host_clipboard,
            hosts::host_clipboard,
            hosts::accept_host_identity,
            cli_path::install_cli,
            skiff_agent::get_skiff_agent,
            skiff_agent::set_skiff_agent,
            skiff_agent::edit_task_type_file,
            skiff_agent::edit_schedule_prompt,
            skiff_agent::schedule_prompt,
            skiff_agent::start_skiff_watch,
            skiff_agent::restart_skiff_watch,
            skiff_agent::start_project_skipper,
            skiff_agent::skipper_files,
            skiff_agent::skipper_file_errors,
            skiff_agent::edit_skipper_file,
            skiff_agent::reset_skipper_file,
            skiff_agent::skipper_rows,
            skiff_agent::remove_skippers,
            skiff_agent::add_skipper,
            skiff_agent::start_fleet_skipper,
            skiff_agent::fleet_takeover_preview,
            skiff_agent::fleet_takeover,
            skiff_agent::rename_fleet,
            skiff_agent::skipper_watch_log,
            skiff_agent::open_skiff_agent,
            skiff_agent::move_skiff_folder,
            ledger::ledger_rows,
            ledger::session_log,
            ledger::ledger_result,
            schedules::schedule_list,
            schedules::cron_preview,
            schedules::schedule_call,
            disk::disk_usage,
            disk::flush_disk,
            disk::set_cache_days,
            disk::set_host_log_days,
            disk::set_ledger_days,
            disk::prune_count,
            disk::prune_ledger,
            disk::set_log_days,
            disk::cache_max_mb,
            disk::set_cache_max_mb,
            disk::disk_open,
            disk::disk_reveal,
            commands::list_sessions,
            commands::daemon_metrics,
            commands::create_session,
            commands::pty_write,
            commands::pty_resize,
            commands::session_seen,
            commands::kill_session,
            commands::rename_session,
            commands::set_session_theme,
            config::list_projects,
            config::get_project,
            config::add_worktree,
            config::list_branches,
            config::remove_worktree,
            config::add_project,
            connection::restart_daemon,
            reload::reload_daemon,
            reload::update_daemon,
            config::inspect_folder,
            config::init_repository,
            config::init_host_repository,
            config::folder_home,
            config::folder_list,
            config::program_list,
            config::usage_read,
            config::folder_create,
            config::folder_places,
            config::set_project_icon,
            config::skipper_avatars,
            config::set_skipper_avatar,
            config::set_skipper_avatar_color,
            config::set_project_short,
            config::set_project_fleet,
            config::set_project_color,
            config::set_project_closed,
            config::remove_project,
            config::set_project_background,
            drops::project_image_upload,
            config::set_project_background_opacity,
            commands::project_background,
            commands::list_files,
            commands::reveal_host_file,
            commands::read_file,
            commands::open_file_copy,
            commands::git_changes,
            commands::git_diff,
            connection::data_plane_status,
            connection::subscribe_data_events,
            commands::open_diff,
            commands::open_settings,
            commands::set_open,
            commands::set_open_peek,
            commands::set_open_command,
            commands::open_choices,
            commands::set_open_app,
            commands::preview_file,
            commands::open_file,
            commands::open_ledger_result,
            commands::opens_window,
            commands::reveal_file,
            commands::open_path,
            commands::open_url,
            config::set_project_changes,
            config::set_project_files,
            config::set_project_theme,
            config::reorder_projects,
            commands::list_themes,
            commands::import_themes,
            commands::open_theme_folder,
            config::get_appearance,
            diagnostics::memory_usage,
            config::get_keys,
            commands::config_path,
            diagnostics::trace_info,
            diagnostics::trace_write,
            diagnostics::trace_set,
            diagnostics::system_load,
            commands::open_config,
            config::set_appearance,
            config::set_font_size,
            config::set_mission_view,
            config::set_language,
            config::set_time_zone,
            config::set_glass,
            config::set_clock,
            commands::list_agents,
            commands::list_agent_sessions,
            config::agent_config,
            config::set_agents,
            config::set_agent_command,
            config::rename_agent,
            config::remove_agent,
            config::restore_agents,
            commands::list_groups,
            commands::session_screen,
            commands::save_group,
            commands::delete_group,
            commands::order_groups,
            streaming::subscribe_output,
            streaming::ack_output,
            streaming::unsubscribe_output,
            streaming::subscribe_events,
            workspace_file::workspace_read,
            workspace_file::workspace_revision,
            workspace_file::workspace_write,
            workspace_file::workspace_launch_file,
            workspace_file::workspace_took,
            workspace_file::workspace_dir,
            workspace_file::workspace_list,
            workspace_file::workspace_rename,
        ]))
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|_app, _event| {
            // Tauri then leaves by `std::process::exit`: no drop ends the
            // ssh links, so they end here.
            if let tauri::RunEvent::Exit = &_event {
                skiff_client::host::ssh::end_all(skiff_client::host::ssh::QUIT_WAIT);
                copies::cleanup();
                badge::clear();
            }
            // A workspace file opened from Finder while Skiff runs, or to start it.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = &_event {
                workspace_file::os_open(_app, urls.iter().map(|u| u.to_string()));
            }
        });
}

/// Wraps the command handler: [`LOCAL_ONLY`] commands are refused while a
/// remote Host is selected, before they run.
fn local_only<R: tauri::Runtime>(
    handler: impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static,
) -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static {
    move |invoke| {
        if invoke.message.command() != "host_route" {
            let Some(entry) = routes::target(&invoke.message) else {
                invoke.resolver.reject(routes::CHANGED);
                return true;
            };
            if LOCAL_ONLY.contains(&invoke.message.command()) && entry.remote() {
                invoke.resolver.reject(LOCAL_ONLY_REFUSED);
                return true;
            }
        }
        handler(invoke)
    }
}

#[cfg(test)]
mod tests {
    /// The registered commands, as `generate_handler!` lists them.
    fn registered() -> Vec<String> {
        let source = include_str!("lib.rs");
        let start = source.find("generate_handler![").unwrap();
        let end = source[start..].find("])").unwrap() + start;
        source[start + "generate_handler![".len()..end]
            .split(',')
            .filter_map(|c| c.trim().rsplit("::").next().map(str::to_string))
            .filter(|c| !c.is_empty())
            .collect()
    }

    #[test]
    fn every_local_only_command_exists_and_none_reaches_a_host_session_path() {
        let all = registered();
        for name in super::LOCAL_ONLY {
            assert!(all.iter().any(|c| c == name), "{name} is not a registered command");
        }
        // Session and terminal commands go through the selected Host, and are
        // gated by its capabilities instead.
        for host in ["list_sessions", "daemon_metrics", "subscribe_events", "subscribe_output", "pty_write", "pty_resize", "session_screen", "create_session", "kill_session", "rename_session", "list_groups", "save_group", "delete_group", "order_groups", "list_agents", "daemon_status", "host_capabilities", "list_hosts", "host_routes", "connect_host", "disconnect_host", "remember_hosts", "list_projects", "get_project", "git_changes", "git_diff", "data_plane_status", "list_files", "read_file", "open_file_copy", "project_background", "project_image_upload",
            "ledger_rows", "ledger_result", "session_log", "schedule_list", "cron_preview", "schedule_call", "get_skiff_agent", "add_worktree", "list_branches", "remove_worktree", "add_project", "inspect_folder", "init_host_repository", "folder_home", "folder_list", "folder_create", "folder_places", "set_project_short", "set_project_fleet", "set_project_color", "set_project_closed", "remove_project", "set_project_background_opacity", "set_project_changes", "set_project_files", "set_project_theme", "reorder_projects",
            "set_skiff_agent", "move_skiff_folder", "open_skiff_agent", "start_skiff_watch", "restart_skiff_watch", "start_project_skipper", "start_fleet_skipper", "skipper_files", "skipper_file_errors", "edit_skipper_file", "edit_task_type_file", "edit_schedule_prompt", "schedule_prompt", "reset_skipper_file", "skipper_rows", "remove_skippers", "add_skipper", "set_host_log_days", "fleet_takeover_preview", "fleet_takeover", "rename_fleet",
            "agent_config", "set_agents", "set_agent_command", "rename_agent", "remove_agent", "restore_agents"] {
            assert!(!super::LOCAL_ONLY.contains(&host), "{host}");
        }
        // M4: project reads and changes and Git status go to the selected
        // Host's data plane (`skiff-host`), never to this Mac's config or git.
        // M5: files and backgrounds come from the Host's data plane too.
        // M6: the ledger, results and Skipper's settings come from it too,
        // and Skipper's settings writes, launch and watcher (#166 R7) and the
        // agent settings (R8) go to it. The watch log stays here.
        // `git init` and every opener of this Mac stay listed.
        for local in ["open_path", "open_file", "open_ledger_result", "reveal_file", "disk_open", "disk_reveal", "open_diff", "preview_file", "init_repository", "restart_daemon", "reload_daemon", "update_daemon", "install_cli", "list_agent_sessions"] {
            assert!(super::LOCAL_ONLY.contains(&local), "{local}");
        }
        // A command added later must be placed on one side or the other.
        let allowed = ["host_route", "set_menu", "quit_app", "menu_layout", "set_menu_layout", "set_window_dark", "clipboard_write", "clipboard_read",
            "peek_owner", "daemon_status", "host_capabilities", "list_hosts", "add_host", "edit_host", "rename_host", "remove_host", "uninstall_preview", "ssh_aliases", "resolve_ssh", "check_host", "host_key_scan", "host_key_trust", "make_key", "unlock_key", "show_public_key", "install_key", "fix_permissions", "install_skiff", "cancel_install", "start_skiff", "turn_on_linger", "update_skiff", "set_host_auto_update", "host_routes", "connect_host", "disconnect_host", "remember_hosts", "set_host_clipboard", "host_clipboard", "accept_host_identity",
            "list_sessions", "daemon_metrics", "create_session", "pty_write", "pty_resize", "session_seen", "kill_session", "rename_session", "set_session_theme", "list_agents", "list_projects", "get_project", "git_changes", "git_diff", "data_plane_status", "list_files", "read_file", "reveal_host_file", "open_file_copy", "project_background", "project_image_upload",
            "ledger_rows", "ledger_result", "session_log", "schedule_list", "cron_preview", "schedule_call", "skipper_watch_log", "get_skiff_agent", "add_worktree", "list_branches", "remove_worktree", "add_project", "inspect_folder", "init_host_repository", "folder_home", "folder_list", "folder_create", "folder_places", "set_project_short", "set_project_fleet", "set_project_color", "set_project_closed", "remove_project", "set_project_icon", "set_project_background", "set_project_background_opacity", "set_project_changes", "set_project_files", "set_project_theme", "reorder_projects",
            "set_skiff_agent", "move_skiff_folder", "open_skiff_agent", "start_skiff_watch", "restart_skiff_watch", "start_project_skipper", "start_fleet_skipper", "skipper_files", "skipper_file_errors", "edit_skipper_file", "edit_task_type_file", "edit_schedule_prompt", "schedule_prompt", "reset_skipper_file", "skipper_rows", "remove_skippers", "add_skipper", "set_host_log_days", "fleet_takeover_preview", "fleet_takeover", "rename_fleet",
            "agent_config", "set_agents", "set_agent_command", "rename_agent", "remove_agent", "restore_agents",
            "opens_window", "open_settings", "set_open", "set_open_command", "set_open_peek", "open_choices", "set_open_app", "program_list", "usage_read", "open_url", "list_themes", "import_themes", "open_theme_folder", "get_appearance",
            "memory_usage", "get_keys", "trace_info", "trace_write", "trace_set", "system_load", "set_appearance", "set_language", "set_time_zone", "set_glass", "set_clock", "set_font_size", "set_mission_view",
            "list_groups", "session_screen", "save_group", "delete_group", "order_groups", "subscribe_output", "ack_output", "unsubscribe_output", "subscribe_events", "subscribe_data_events",
            "workspace_read", "workspace_revision", "workspace_write", "workspace_launch_file", "workspace_took", "workspace_dir", "workspace_list", "workspace_rename",
            // This computer's Disk use and Files, whichever Host is shown. A drop or an Insert on a remote Host's pane goes to that Host.
            "disk_usage", "flush_disk", "set_cache_days", "set_log_days", "cache_max_mb", "set_cache_max_mb", "set_ledger_days", "prune_count", "prune_ledger",
            "drop_files", "clipboard_image", "images", "image_thumb", "image_insert", "image_pin", "image_delete", "open_image", "agent_cache_flags",
            // This app's own updater and restart, whichever Host is shown.
            "update_off", "relaunch_app",
            // This desktop's own notifications, whichever Host is shown.
            "notify_show", "notify_remove",
            // This desktop's app icon count, whichever Host is shown.
            "set_waiting_badge"];
        for c in &all {
            assert!(super::LOCAL_ONLY.contains(&c.as_str()) || allowed.contains(&c.as_str()), "{c}: decide whether a remote Host may run it");
        }
    }
}
