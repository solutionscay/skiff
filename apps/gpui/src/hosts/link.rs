//! One try to reach a remote Host, as the desktop app's `connection/remote.rs`
//! does it: the SSH forward of `skiff-client`, the first Ping, the identity
//! against its pin, then the connection the window uses. It never starts,
//! reloads, stops or installs anything on the Host. Every failure has its
//! cause in plain words that never repeat ssh's own output.
use std::{path::PathBuf, sync::Arc, time::Duration};

use async_channel::Receiver;
use skiff_client::host::{
    check,
    known::{KnownHost, forward_dir},
    local::HostSelection,
    ssh::{self, SshError, SshOptions},
};
use skiff_host_api::HostId;

use super::store;
use crate::daemon::{self, Connection, Scope, Update};

/// How long a remote skiffd may take to answer the first Ping.
const HELLO_TIMEOUT: Duration = Duration::from_secs(15);

/// A remote Host that answered as itself.
pub struct Reached {
    pub connection: Connection,
    pub updates: Receiver<Update>,
    /// skiffd's socket there, as this try found or used it.
    pub socket: Option<String>,
}

/// Why a try did not reach the Host.
pub struct Failure {
    pub message: String,
    /// The Host answered with another identity than its pin: this one.
    pub received: Option<HostId>,
}

/// The remote skiffd did not answer the first Ping in time.
#[derive(Debug)]
struct Silent;
impl std::fmt::Display for Silent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "no answer within {}s", HELLO_TIMEOUT.as_secs())
    }
}
impl std::error::Error for Silent {}

/// The remote skiffd speaks another protocol than this app: this one.
#[derive(Debug)]
struct Protocol(u32);
impl std::fmt::Display for Protocol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "protocol {}", self.0)
    }
}
impl std::error::Error for Protocol {}

/// Connects to `host`. `socket`: its skiffd socket from an earlier try of
/// this app run. `file`: the hosts.toml that holds its pin. `log`: each line
/// of progress, as it comes.
pub async fn reach(
    host: KnownHost,
    socket: Option<String>,
    options: SshOptions,
    file: PathBuf,
    owner: String,
    log: impl Fn(String) + Send + Sync + 'static,
) -> Result<Reached, Failure> {
    let plain = |message: String| Failure {
        message,
        received: None,
    };
    let pin = host
        .host_id
        .clone()
        .map(HostId::try_from)
        .transpose()
        .map_err(plain)?;
    let selection = HostSelection::ssh(
        host.target_with(socket),
        options.clone(),
        forward_dir(&host.id),
        pin,
    )
    .map_err(plain)?;
    match ssh::with_connect_log(log, attempt(&host, &selection, file, owner)).await {
        Ok(reached) => Ok(reached),
        Err(e) => {
            let e = refine_refused(e, &selection, &options).await;
            Err(failure(&e, &host.destination))
        }
    }
}

async fn attempt(
    host: &KnownHost,
    selection: &HostSelection,
    file: PathBuf,
    owner: String,
) -> anyhow::Result<Reached> {
    let mut pending = selection.connect().await?;
    let info = match tokio::time::timeout(HELLO_TIMEOUT, pending.daemon_info()).await {
        Ok(info) => info?,
        Err(_) => anyhow::bail!(Silent),
    };
    ssh::connect_note(format!(
        "skiffd {}, protocol {}",
        info.version, info.protocol
    ));
    // This client sends skiffd's own frames for every action. With another
    // protocol there, it sends none.
    if info.protocol != skiff_core::PROTOCOL {
        anyhow::bail!(Protocol(info.protocol));
    }
    let first = selection.pinned().is_none();
    let selected = Arc::new(pending.activate().await?);
    if first {
        // The first identity becomes the Host's pin before anything uses it:
        // stored in hosts.toml first, then pinned here.
        let id = selected.connection().hello().host.host_id.clone();
        let (known, pinned) = (host.id.clone(), id.clone());
        tokio::task::spawn_blocking(move || store::pin_first(&file, &known, &id)).await??;
        selection.repin(pinned);
    }
    let socket = selection.remote_socket();
    let scope = Scope::Remote {
        name: host.name.clone(),
        selection: selection.clone(),
        identity: selected.connection().hello().host.host_id.clone(),
    };
    let (connection, updates) =
        daemon::serve(selected.client(), scope, owner, Some(selected)).await?;
    Ok(Reached {
        connection,
        updates,
        socket,
    })
}

/// A refused channel names two causes. The probe looks at the socket: when
/// one is there, the sshd blocks the forward. Any other error stays.
async fn refine_refused(
    e: anyhow::Error,
    selection: &HostSelection,
    options: &SshOptions,
) -> anyhow::Error {
    let (Some(SshError::NoSkiffd { .. }), Some(target)) =
        (e.downcast_ref::<SshError>(), selection.ssh_target())
    else {
        return e;
    };
    match check::run_probe(target, options).await {
        Ok(check::ProbeRun::Probed(probe, _)) => match e.downcast::<SshError>() {
            Ok(ssh) => ssh.refine(probe.socket_live).into(),
            Err(e) => e,
        },
        _ => e,
    }
}

/// The words for a failed try. Only known causes are named. Anything else
/// gets one plain line with what to check.
fn failure(e: &anyhow::Error, destination: &str) -> Failure {
    let plain = |message: String| Failure {
        message,
        received: None,
    };
    if let Some(e) = e.downcast_ref::<SshError>() {
        return plain(e.to_string());
    }
    if let Some(Protocol(theirs)) = e.downcast_ref::<Protocol>() {
        return plain(if *theirs < skiff_core::PROTOCOL {
            format!("{destination} runs an older Skiff. Update Skiff on {destination}.")
        } else {
            format!(
                "{destination} runs a newer Skiff. This computer runs {}. Update Skiff on this computer.",
                skiff_client::skipper::CLI_VERSION
            )
        });
    }
    match e.downcast_ref::<skiff_host_api::Error>() {
        Some(skiff_host_api::Error::IdentityChanged { received, .. }) => Failure {
            message: format!(
                "{destination} answers as another Skiff Host than before. Skiff stopped and sends nothing to it. \
                 If you expect this, as after Skiff was reinstalled there, accept the new identity."
            ),
            received: Some(received.clone()),
        },
        Some(skiff_host_api::Error::MalformedContract { .. }) => plain(format!(
            "Skiff cannot read the replies from the sessions service on {destination}. Settings › Hosts checks {destination}."
        )),
        _ if e.downcast_ref::<Silent>().is_some() => plain(format!(
            "skiffd on {destination} did not answer within {} s. Settings › Hosts checks {destination}.",
            HELLO_TIMEOUT.as_secs()
        )),
        _ => plain(format!(
            "Cannot reach skiffd on {destination} over ssh. Settings › Hosts checks {destination} and finds the cause."
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each failure names a cause in words that never repeat ssh's output,
    /// and a changed identity carries the one that answered.
    #[test]
    fn failures_name_a_cause_and_carry_a_changed_identity() {
        let d = "devbox";
        let ssh = SshError::HostKeyUnknown(d.into());
        assert_eq!(failure(&ssh.clone().into(), d).message, ssh.to_string());
        let id = |s: &str| HostId::try_from(s.to_owned()).unwrap();
        let changed = skiff_host_api::Error::IdentityChanged {
            expected: id("A"),
            received: id("B"),
        };
        assert_eq!(failure(&changed.into(), d).received, Some(id("B")));
        let older = failure(&Protocol(0).into(), d);
        assert!(older.message.contains("older Skiff"), "{}", older.message);
        let unknown = failure(
            &anyhow::anyhow!("connect /tmp/skiff-501-1/9-0/skiffd.sock: No such file"),
            d,
        );
        assert!(
            unknown.message.contains("Settings › Hosts") && !unknown.message.contains("/tmp"),
            "{}",
            unknown.message
        );
    }
}
