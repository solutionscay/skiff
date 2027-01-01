//! Desktop preferences belong to this computer, even while viewing a remote Host.
use gpui::{AnyElement, Context, IntoElement, Styled, prelude::FluentBuilder};

use super::kit::{Btn, Col};
use crate::{
    Workspace, hosts,
    i18n::{arg, tr},
    ui::Act,
};

enum Preference {
    Checks,
    Downloads,
    Managed,
    Host(String),
}

impl Workspace {
    fn save_update_preference(&mut self, pref: &Preference, on: bool, cx: &mut Context<Self>) {
        let saved = match pref {
            Preference::Checks | Preference::Downloads => {
                let checks = matches!(pref, Preference::Checks);
                #[cfg(target_os = "linux")]
                let saved = self.set_update_preference(checks, on, cx);
                #[cfg(target_os = "macos")]
                let saved = crate::macos_update::set_preference(checks, on);
                saved
            }
            Preference::Managed => hosts::set_managed_updates_enabled(on).is_ok(),
            Preference::Host(id) => {
                if !hosts::managed_updates_enabled() {
                    return;
                }
                let saved = hosts::store::set_auto_update(&self.hosts.file(), id, on).is_ok();
                self.hosts_reload(cx);
                saved
            }
        };
        if let Some(settings) = &mut self.settings {
            settings.update_error = (!saved).then(|| tr("gpui.updateSaveFailed").into());
        }
    }

    pub(super) fn page_updates(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        #[cfg(target_os = "linux")]
        let (available, checks, downloads) = crate::updater::preferences();
        #[cfg(target_os = "macos")]
        let (available, checks, downloads) = crate::macos_update::preferences();

        #[cfg(target_os = "linux")]
        let checking = self.updater.checking();
        #[cfg(target_os = "macos")]
        let checking = false;
        let check = self.set_btn(
            "updates-check",
            tr(if checking {
                "update.tagChecking"
            } else {
                "cmd.checkUpdates"
            }),
            Btn::Std,
            (!checking && (available || cfg!(target_os = "linux"))).then(|| {
                Self::press(cx, |this, _, window, cx| {
                    this.run(Act::CheckUpdates, window, cx);
                    cx.notify();
                })
            }),
            cx,
        );
        let mut rows = vec![
            self.set_head(tr("gpui.updates"), vec![check.into_any_element()], cx),
            self.set_band(tr("gpui.desktopUpdates"), env!("CARGO_PKG_VERSION"), vec![]),
            self.set_note(tr("gpui.updateReloads")),
        ];
        let switch = |pref: Preference, name: &str, on, enabled: bool| {
            let (id, label) = match &pref {
                Preference::Host(id) => (
                    format!("host-auto:{id}"),
                    arg("gpui.hostUpdateCheck", "name", name),
                ),
                Preference::Checks => ("updates-checks".into(), name.to_owned()),
                Preference::Downloads => ("updates-downloads".into(), name.to_owned()),
                Preference::Managed => ("updates-managed".into(), name.to_owned()),
            };
            let toggle = self
                .set_switch(
                    id,
                    on,
                    if enabled {
                        Some(Box::new(move |this, next, cx| {
                            this.save_update_preference(&pref, next, cx)
                        }))
                    } else {
                        None
                    },
                    cx,
                )
                .accessibility_label(label)
                .when(!enabled, |s| s.opacity(0.45));
            self.set_row(
                &[Col::Grow, Col::W(80.)],
                vec![self.cell_text(name), toggle.into_any_element()],
            )
            .into_any_element()
        };
        rows.push(switch(
            Preference::Checks,
            tr("gpui.autoCheck"),
            checks,
            available,
        ));
        rows.push(switch(
            Preference::Downloads,
            tr(if cfg!(target_os = "macos") {
                "gpui.autoInstall"
            } else {
                "gpui.autoDownload"
            }),
            downloads,
            available && checks,
        ));
        let managed = hosts::managed_updates_enabled();
        rows.push(self.set_band(tr("gpui.managedServers"), "", vec![]));
        rows.push(switch(
            Preference::Managed,
            tr("gpui.managedUpdates"),
            managed,
            true,
        ));
        for host in &self.hosts.known {
            rows.push(switch(
                Preference::Host(host.id.clone()),
                &host.name,
                host.auto_update,
                managed,
            ));
        }
        if let Some(error) = self
            .settings
            .as_ref()
            .and_then(|s| s.update_error.as_deref())
        {
            rows.push(self.set_error(error));
        }
        rows
    }
}
