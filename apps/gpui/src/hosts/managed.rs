//! GPUI's opt-in is independent of the per-Host setting in hosts.toml.
use std::{
    collections::HashSet,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::Context;
use skiff_client::host::{
    check::{self, Fix},
    known::KnownHost,
};
use skiff_core::VERSION;

use super::{link, recovery};
use crate::Workspace;

const KEY: &str = "managed_host_updates";
static ENABLED: AtomicBool = AtomicBool::new(false);
static PREFERENCE: Mutex<()> = Mutex::new(());
static CHECKED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

// Read before the window renders and on the worker when a Host connects.
pub(super) fn warm() {
    let _guard = PREFERENCE.lock().unwrap();
    ENABLED.store(
        crate::store::get(KEY).as_deref() == Some("true"),
        Ordering::Release,
    );
}

pub(crate) fn managed_updates_enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

pub(crate) fn set_managed_updates_enabled(on: bool) -> Result<(), String> {
    let _guard = PREFERENCE.lock().unwrap();
    crate::store::try_set(KEY, on.then_some("true")).map_err(|e| e.to_string())?;
    ENABLED.store(on, Ordering::Release);
    Ok(())
}

fn eligible(global: bool, host: &KnownHost, identity: &str, version: &str) -> bool {
    global
        && host.auto_update
        && host.host_id.as_deref() == Some(identity)
        && version.split('.').count() == 3
        && version.split('.').all(|part| part.parse::<u64>().is_ok())
        && check::newer(VERSION, version)
}

impl Workspace {
    // Only after host_tried accepts this connection. Keep the exact login,
    // including any pin just saved by the first successful connection.
    pub(super) fn check_managed_update(
        &mut self,
        mut host: KnownHost,
        generation: u64,
        reached: &link::Reached,
        cx: &mut Context<Self>,
    ) {
        let (Some(identity), Some(socket)) = (&reached.connection.identity, &reached.socket) else {
            return;
        };
        let identity = identity.as_str();
        if host.host_id.is_none() {
            host.host_id = Some(identity.to_owned());
            host.clipboard_host = None;
        }
        let version = &reached.connection.version;
        if self.hosts.find(&host.id) != Some(&host)
            || !eligible(managed_updates_enabled(), &host, identity, version)
            || !CHECKED.lock().unwrap().insert(identity.to_owned())
        {
            return;
        }
        let file = self.hosts.file();
        let options = self.hosts.options();
        let socket = socket.clone();
        let version = version.clone();
        let task = self.rt.spawn(async move {
            warm();
            if !managed_updates_enabled() || recovery::unchanged(&file, &host).is_err() {
                return None;
            }
            let mut input = recovery::input(&host, &Default::default()).ok()?;
            input.home = None;
            input.agent = false;
            let report = recovery::report(input, &options).await;
            warm();
            if report.socket.as_ref() != Some(&socket)
                || report.host_id != host.host_id
                || report.installed.as_ref() != Some(&version)
                || !recovery::offered(&host, &report, Fix::UpdateSkiff, false)
                || recovery::unchanged(&file, &host).is_err()
            {
                return None;
            }
            // install::update(false, false) can still install without a
            // current link or stop skiffd after a failed reload. Until the
            // server enforces a pinned, reload-only operation under its lock,
            // leave the verified update to the existing manual recovery.
            Some((host, version))
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some((host, version))) = task.await else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                let id = Some(host.id.clone());
                if managed_updates_enabled()
                    && view.host_route(&id) == Some(generation)
                    && view.hosts.up(id.as_deref())
                    && view.hosts.find(&host.id) == Some(&host)
                {
                    view.host_note(&host.id, |memo| {
                        memo.skiff = Some(version);
                        memo.update = true;
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_update_requires_both_preferences_and_pinned_older_host() {
        let mut host = KnownHost::new("dev".into());
        host.host_id = Some("A".into());
        assert!(!eligible(false, &host, "A", "0.0.0"));
        assert!(eligible(true, &host, "A", "0.0.0"));
        assert!(!eligible(true, &host, "B", "0.0.0"));
        for version in [VERSION, "9999.0.0", "unknown"] {
            assert!(!eligible(true, &host, "A", version));
        }
        host.auto_update = false;
        assert!(!eligible(true, &host, "A", "0.0.0"));
    }
}
