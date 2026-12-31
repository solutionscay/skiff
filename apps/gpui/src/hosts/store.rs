//! Every write of `hosts.toml`, as the desktop app's `hosts/store.rs` and
//! `hosts/form.rs` do them: one locked step from the read to the rename, the
//! checked form, and the identity a Host first reported.
use crate::i18n;
use std::path::Path;

use anyhow::{Result, anyhow, bail, ensure};
use skiff_client::host::{
    known::{Hosts, KnownHost, load},
    ssh::SshTarget,
};
use skiff_host_api::HostId;

/// Changes the file as one step for every window and app run. An exclusive
/// lock on `hosts.toml.lock`, beside it, is held from the read to the rename.
/// Nothing is written when `change` fails or changes nothing.
pub fn update<T>(path: &Path, change: impl FnOnce(&mut Hosts) -> Result<T>) -> Result<T> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let lock = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("toml.lock"))?;
    // Released when `lock` closes, or when the process ends.
    lock.lock()?;
    let before = load(path)?;
    let mut hosts = before.clone();
    let out = change(&mut hosts)?;
    if hosts != before {
        // A complete file or none: written beside, then renamed over.
        let temp = path.with_extension(format!("toml.{}.tmp", std::process::id()));
        std::fs::write(&temp, toml::to_string(&hosts)?)?;
        std::fs::rename(&temp, path)?;
    }
    Ok(out)
}

/// What the Add and Edit form holds. Empty name, user or port: the name
/// comes from the server, user and port from ssh config.
#[derive(Clone, Default, PartialEq)]
pub struct Form {
    pub name: String,
    pub destination: String,
    pub user: String,
    pub port: String,
}

impl Form {
    /// The checked values: the name and the login. The login has no socket.
    pub fn parse(&self) -> Result<(String, SshTarget)> {
        let destination = self.destination.trim().to_owned();
        ensure!(
            !destination.is_empty(),
            i18n::tr("gpui.pickServer")
        );
        let user = Some(self.user.trim().to_owned()).filter(|u| !u.is_empty());
        let port = match self.port.trim() {
            "" => None,
            p => Some(
                p.parse::<u16>()
                    .ok()
                    .filter(|&p| p > 0)
                    .ok_or_else(|| anyhow!(i18n::tr("gpui.port")))?,
            ),
        };
        let target = SshTarget {
            destination,
            user,
            port,
            socket: String::new(),
        };
        target.validate_login().map_err(anyhow::Error::msg)?;
        let name = match self.name.trim() {
            "" => default_name(&target.destination),
            n => n.to_owned(),
        };
        ensure!(
            !name.chars().any(|c| c.is_control()),
            i18n::tr("gpui.singleName")
        );
        Ok((name, target))
    }
}

/// The alias, or the host part of `user@host`.
pub fn default_name(destination: &str) -> String {
    destination
        .rsplit('@')
        .next()
        .unwrap_or(destination)
        .to_owned()
}

/// Refuses a name or a login that another Host has. `except`: the Host in edit.
fn check_unique(hosts: &Hosts, name: &str, target: &SshTarget, except: Option<&str>) -> Result<()> {
    let others = || hosts.hosts.iter().filter(|h| Some(h.id.as_str()) != except);
    if let Some(h) = others().find(|h| h.logs_in_as(target)) {
        bail!(i18n::fill(i18n::local("{name} is in the list already.", "{name} ya está en la lista.", "{name} 已在列表中。"), &[("name", &h.name)]));
    }
    ensure!(
        !others().any(|h| h.name.eq_ignore_ascii_case(name)),
        i18n::tr("gpui.duplicateName")
    );
    Ok(())
}

fn known<'a>(hosts: &'a mut Hosts, id: &str) -> Result<&'a mut KnownHost> {
    hosts
        .hosts
        .iter_mut()
        .find(|h| h.id == id)
        .ok_or_else(|| anyhow!(i18n::tr("gpui.hostGone")))
}

/// A new local id: `h_` and 8 hex digits, not in the list yet.
fn new_id(hosts: &Hosts) -> Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open("/dev/urandom")?;
    loop {
        let mut b = [0u8; 4];
        f.read_exact(&mut b)?;
        let id = format!("h_{:08x}", u32::from_be_bytes(b));
        if hosts.find(&id).is_none() {
            return Ok(id);
        }
    }
}

/// Adds a remote Host and answers its id. It does not connect.
pub fn add(path: &Path, form: &Form) -> Result<String> {
    let (name, target) = form.parse()?;
    update(path, |hosts| {
        check_unique(hosts, &name, &target, None)?;
        let id = new_id(hosts)?;
        hosts.hosts.push(KnownHost {
            id: id.clone(),
            name,
            destination: target.destination,
            user: target.user,
            port: target.port,
            host_id: None,
            clipboard_host: None,
            auto_update: true,
        });
        Ok(id)
    })
}

/// Changes a Host's name, server, user or port. Its id and its pin stay: if
/// another machine answers there now, the pin catches it. `shown`: this
/// window shows the Host, so only its name can change. True: the login moved.
pub fn edit(path: &Path, id: &str, form: &Form, shown: bool) -> Result<bool> {
    let (name, target) = form.parse()?;
    update(path, |hosts| {
        check_unique(hosts, &name, &target, Some(id))?;
        let h = known(hosts, id)?;
        let moved = !h.logs_in_as(&target);
        ensure!(
            !(moved && shown),
            i18n::fill(i18n::local(
                "This window shows {name}. Pick another Host first, then change its server.",
                "Esta ventana muestra {name}. Elige otro Host antes de cambiar el servidor.",
                "此窗口正在显示 {name}。请先选择其他 Host，再更改服务器。",
            ), &[("name", &h.name)])
        );
        h.name = name;
        h.destination = target.destination;
        h.user = target.user;
        h.port = target.port;
        Ok(moved)
    })
}

/// Changes only the shown name.
pub fn rename(path: &Path, id: &str, name: &str) -> Result<()> {
    update(path, |hosts| {
        let name = name.trim().to_owned();
        ensure!(
            !name.is_empty() && !name.chars().any(|c| c.is_control()),
            i18n::tr("gpui.singleName")
        );
        let me = known(hosts, id)?.target_with(None);
        check_unique(hosts, &name, &me, Some(id))?;
        known(hosts, id)?.name = name;
        Ok(())
    })
}

/// Forgets a remote Host here. Nothing changes on the server.
pub fn remove(path: &Path, id: &str) -> Result<()> {
    update(path, |hosts| {
        hosts.hosts.retain(|h| h.id != id);
        if hosts.selected.as_deref() == Some(id) {
            hosts.selected = None;
        }
        Ok(())
    })
}

pub fn set_auto_update(path: &Path, id: &str, on: bool) -> Result<()> {
    update(path, |hosts| {
        known(hosts, id)?.auto_update = on;
        Ok(())
    })
}

/// Stores the identity a Host reported on its first accepted connection: a
/// compare-and-set under [`update`]'s lock. The file decides: when another
/// window or run stored a different one first, this one is refused as a
/// changed identity. Ok only once the pin is on disk.
pub fn pin_first(path: &Path, id: &str, host_id: &HostId) -> Result<()> {
    update(path, |hosts| {
        let h = known(hosts, id)?;
        match &h.host_id {
            Some(pin) if pin == host_id.as_str() => Ok(()),
            Some(pin) => Err(skiff_host_api::Error::IdentityChanged {
                expected: HostId::try_from(pin.clone()).map_err(anyhow::Error::msg)?,
                received: host_id.clone(),
            }
            .into()),
            None => {
                h.host_id = Some(host_id.as_str().to_owned());
                h.clipboard_host = None;
                Ok(())
            }
        }
    })
}

/// Makes `host_id` the identity Host `id` must report, as the person
/// accepted it. The clipboard permission of the old identity goes.
pub fn accept_checked_identity(path: &Path, tried: &KnownHost, host_id: &HostId) -> Result<()> {
    update(path, |hosts| {
        let h = known(hosts, &tried.id)?;
        ensure!(&*h == tried, i18n::tr("gpui.identityChanged"));
        h.host_id = Some(host_id.as_str().to_owned());
        h.clipboard_host = None;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(destination: &str, name: &str) -> Form {
        Form {
            name: name.into(),
            destination: destination.into(),
            ..Form::default()
        }
    }

    /// The store keeps the desktop app's rules: one login and one name for
    /// each Host, a pin that only the person replaces, and a file that
    /// skiff-client reads back.
    #[test]
    fn the_store_keeps_logins_names_and_the_first_identity() {
        let dir = std::env::temp_dir().join(format!("skiff-gpui-hosts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("hosts.toml");
        let id = add(&file, &form("alice@devbox", "")).unwrap();
        let hosts = load(&file).unwrap();
        assert_eq!(hosts.hosts[0].name, "devbox");
        assert!(hosts.hosts[0].auto_update);
        assert!(add(&file, &form("alice@devbox", "other")).is_err());
        assert!(add(&file, &form("lab", "DEVBOX")).is_err());
        assert!(add(&file, &form("-oProxyCommand=x", "")).is_err());
        // The shown Host keeps its server.
        assert!(edit(&file, &id, &form("lab", "devbox"), true).is_err());
        assert!(edit(&file, &id, &form("alice@devbox", "box"), true).is_ok());
        let a = HostId::try_from("A".to_owned()).unwrap();
        let b = HostId::try_from("B".to_owned()).unwrap();
        pin_first(&file, &id, &a).unwrap();
        pin_first(&file, &id, &a).unwrap();
        let changed = pin_first(&file, &id, &b).unwrap_err();
        assert!(matches!(
            changed.downcast_ref(),
            Some(skiff_host_api::Error::IdentityChanged { .. })
        ));
        assert_eq!(load(&file).unwrap().hosts[0].host_id.as_deref(), Some("A"));
        accept_checked_identity(&file, &load(&file).unwrap().hosts[0], &b).unwrap();
        assert_eq!(load(&file).unwrap().hosts[0].host_id.as_deref(), Some("B"));
        remove(&file, &id).unwrap();
        assert!(load(&file).unwrap().hosts.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
