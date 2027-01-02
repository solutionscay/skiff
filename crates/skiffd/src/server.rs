//! One task per client connection. Fast requests are answered in order, slow
//! ones in order on a second task; events and subscribed output are
//! interleaved on the same connection.

use std::{
    collections::HashMap,
    os::fd::{AsFd, AsRawFd, OwnedFd},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use anyhow::Result;
use skiff_core::{
    protocol::{Envelope, Event, Reply, Request, Response, ServerMessage},
    session::SessionId,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
    sync::{broadcast, mpsc, Semaphore},
    task::{JoinHandle, JoinSet},
};

use crate::session::{Chunk, Session, SessionPool};

mod slow;
use slow::{answer_slow, Work};

/// A request or a piece of output slower than this is logged at debug level.
const SLOW: Duration = Duration::from_millis(50);
/// The largest request line a client may send, newline included.
const MAX_REQUEST: usize = 64 * 1024 * 1024;

/// The ms since `since`, when that is longer than [`SLOW`].
fn slow_ms(since: Instant) -> Option<u128> {
    let took = since.elapsed();
    (took > SLOW).then_some(took.as_millis())
}

/// Numbers each client connection, for the watcher registry.
static CONNECTIONS: AtomicU64 = AtomicU64::new(1);

/// What `ping` reports in place of the version, from [`take_test_version`].
static TEST_VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// A debug build started with `SKIFF_TEST_REPORT_VERSION` reports that
/// version to `ping`, so the app's update tests meet an older daemon. It
/// takes the variable out of the environment: the image a reload execs, and
/// every session, see none, and the reloaded daemon reports its own version.
/// Call it before any thread starts. A release build ignores the variable.
pub fn take_test_version() {
    const VAR: &str = "SKIFF_TEST_REPORT_VERSION";
    if cfg!(debug_assertions) {
        if let Some(v) = std::env::var_os(VAR) {
            let _ = TEST_VERSION.set(v.to_string_lossy().into_owned());
            std::env::remove_var(VAR);
        }
    }
}

/// Ends the connection's watcher and peek owner registrations, on every way
/// out of [`handle`].
struct Unwatch {
    pool: Arc<SessionPool>,
    conn: u64,
}

impl Drop for Unwatch {
    fn drop(&mut self) {
        self.pool.unwatch(self.conn);
    }
}

struct Control {
    queue: mpsc::Sender<ServerMessage>,
    socket: OwnedFd,
    dropped: AtomicBool,
}

impl Control {
    fn send(&self, message: ServerMessage) -> Result<()> {
        if let Err(error) = self.queue.try_send(message) {
            if matches!(error, mpsc::error::TrySendError::Full(_)) {
                self.disconnect();
            }
            anyhow::bail!("client control queue unavailable");
        }
        Ok(())
    }

    fn disconnect(&self) {
        if self.dropped.swap(true, Ordering::AcqRel) { return }
        tracing::warn!("client queue full, closing connection");
        // Wake both the request reader and a writer blocked on the peer.
        unsafe { libc::shutdown(self.socket.as_raw_fd(), libc::SHUT_RDWR) };
    }
}

// Tokio reads kernel credentials from the accepted Unix socket. A missing
// PID is allowed, but a missing or different user ID is not.
fn peer_pid(stream: &UnixStream, daemon_uid: libc::uid_t) -> Result<Option<u32>> {
    let cred = stream.peer_cred()?;
    anyhow::ensure!(cred.uid() == daemon_uid, "peer user mismatch");
    Ok(cred.pid().and_then(|p| u32::try_from(p).ok()))
}

pub async fn handle(stream: UnixStream, pool: Arc<SessionPool>) -> Result<()> {
    // SAFETY: geteuid takes no arguments and cannot fail.
    let Ok(peer) = peer_pid(&stream, unsafe { libc::geteuid() }) else {
        tracing::warn!("connection refused: could not verify a same-user peer");
        return Ok(());
    };
    let conn = CONNECTIONS.fetch_add(1, Ordering::Relaxed);
    let _unwatch = Unwatch { pool: pool.clone(), conn };
    let socket = stream.as_fd().try_clone_to_owned()?;
    let (rd, mut wr) = stream.into_split();
    // Output and snapshots, with when the PTY read of the output's first byte came.
    let (tx, mut rx) = mpsc::channel::<(ServerMessage, Option<Instant>)>(4096);
    // Give replies priority over output. Disconnect a peer that stops reading.
    let (queue, mut ctl_rx) = mpsc::channel(256);
    let ctl = Arc::new(Control { queue, socket, dropped: AtomicBool::new(false) });
    // Pages of the event log. One at a time: the next is read from the file
    // when the socket took this one.
    let (log_tx, mut log_rx) = mpsc::channel::<ServerMessage>(1);

    let writer = tokio::spawn(async move {
        loop {
            let (msg, read) = tokio::select! {
                biased;
                Some(msg) = ctl_rx.recv() => (msg, None),
                Some(msg) = log_rx.recv() => (msg, None),
                Some(out) = rx.recv() => out,
                else => break,
            };
            let mut line = serde_json::to_vec(&msg)?;
            line.push(b'\n');
            wr.write_all(&line).await?;
            if let (Some(read), ServerMessage::Event(Event::Output { session, .. })) = (read, &msg) {
                if let Some(ms) = slow_ms(read) {
                    tracing::debug!("output of {session} took {ms} ms from PTY read to send");
                }
            }
        }
        anyhow::Ok(())
    });

    // Every client hears every state change.
    let mut pool_events = pool.subscribe();
    let ctl_events = ctl.clone();
    let events_task = tokio::spawn(async move {
        loop {
            match pool_events.recv().await {
                Ok(e) => {
                    if ctl_events.send(ServerMessage::Event(e)).is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!("client lagged {n} events");
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    // Slow requests answer from here, in the order they came. A reply can
    // pass one from this queue; the client matches replies by id.
    let (slow_tx, mut slow_rx) = mpsc::channel::<(u64, &'static str, Work, Instant)>(64);
    let slow_task = {
        let ctl = ctl.clone();
        let pool = pool.clone();
        tokio::spawn(async move {
            while let Some((id, name, work, since)) = slow_rx.recv().await {
                let response = answer_slow(pool.clone(), work).await;
                if let Some(ms) = slow_ms(since) {
                    tracing::debug!("request {name} took {ms} ms");
                }
                if ctl.send(ServerMessage::Reply(Reply { id, response })).is_err() {
                    break;
                }
            }
        })
    };

    let mut subs: HashMap<SessionId, JoinHandle<()>> = HashMap::new();
    let mut logs: Vec<JoinHandle<()>> = Vec::new();
    let mut reader = BufReader::new(rd);
    loop {
        // At most MAX_REQUEST bytes: a longer frame closes the connection
        // before it can fill the daemon's memory.
        let mut frame = Vec::new();
        match (&mut reader).take(MAX_REQUEST as u64 + 1).read_until(b'\n', &mut frame).await {
            Ok(0) | Err(_) => break,
            Ok(_) if frame.len() > MAX_REQUEST => {
                tracing::warn!("a client sent a request over {MAX_REQUEST} bytes; its connection is closed");
                break;
            }
            Ok(_) => {}
        }
        let Ok(line) = String::from_utf8(frame) else { break };
        if line.trim().is_empty() {
            continue;
        }
        let env: Envelope = match serde_json::from_str(&line) {
            Ok(e) => e,
            Err(e) => {
                // Answer with the request's id when it has one, so the
                // client does not wait forever on a command we do not know.
                let id = serde_json::from_str::<serde_json::Value>(&line)
                    .ok()
                    .and_then(|v| v.get("id").and_then(|i| i.as_u64()))
                    .unwrap_or(0);
                let reply = Reply {
                    id,
                    response: Response::Error {
                        message: format!("bad request: {e}"),
                    },
                };
                if ctl.send(ServerMessage::Reply(reply)).is_err() { break; }
                continue;
            }
        };

        let since = Instant::now();
        let name = env.request.name();
        let response = match env.request {
            Request::Ping => Response::Pong {
                version: TEST_VERSION.get().map_or(skiff_core::VERSION, |v| v.as_str()).to_string(),
                protocol: skiff_core::PROTOCOL,
                reload_state: Some(crate::session::reload::HANDOVER),
                pid: Some(std::process::id()),
                debug: Some(cfg!(debug_assertions)),
                identity: crate::identity::get(),
                features: {
                    let mut features = vec![skiff_core::protocol::FEATURE_PROGRAM_STATUS.to_string(), skiff_core::protocol::FEATURE_TASK_CHECK.to_string()];
                    if crate::events::serves() {
                        features.push(skiff_core::events::FEATURE.into());
                    }
                    features
                },
            },
            // The event log answers from its own thread. Each request waits
            // for it on a task of its own, so this connection reads on.
            req @ (Request::EventsOpen { .. } | Request::EventsAck { .. } | Request::EventsRead { .. } | Request::EventsStatus) => {
                let (ctl, log_tx, id) = (ctl.clone(), log_tx.clone(), env.id);
                logs.push(tokio::spawn(async move {
                    let (response, follow) = answer_events(conn, req).await;
                    if ctl.send(ServerMessage::Reply(Reply { id, response })).is_err() {
                        return;
                    }
                    if let Some((sub, opened)) = follow {
                        crate::events::follow(conn, sub, opened, log_tx).await;
                    }
                }));
                logs.retain(|t| !t.is_finished());
                continue;
            }
            // Writes before this one on the connection are queued already;
            // the reload drains them. It answers only when it fails: success
            // execs and closes the connection.
            Request::Reload { binary } => {
                let ctl = ctl.clone();
                let pool = pool.clone();
                let id = env.id;
                tokio::spawn(async move {
                    let message = match tokio::task::spawn_blocking(move || pool.reload(binary)).await {
                        Ok(Err(e)) => format!("{e:#}"),
                        Ok(Ok(never)) => match never {},
                        Err(e) => format!("reload: {e}"),
                    };
                    let _ = ctl.send(ServerMessage::Reply(Reply { id, response: Response::Error { message } }));
                });
                continue;
            }
            Request::Shutdown => {
                tracing::info!("shutdown requested over the socket");
                crate::stop::request();
                Response::Ok
            }
            Request::ListSessions => Response::Sessions {
                sessions: pool.list(),
                workspace_load: Some(pool.workspace_load()),
            },
            Request::DaemonMetrics => Response::DaemonMetrics { metrics: pool.metrics() },
            req @ (Request::CreateSession { .. }
            | Request::ResolvePrograms { .. }
            | Request::CheckTask { .. }
            | Request::ListAgents
            | Request::ListAgentSessions { .. }
            | Request::Coordinator { .. }) => {
                let work = match req {
                    Request::CheckTask { token, name } => pool.register_task_check(token, name).map(|check| check.map(Work::Check)),
                    other => Ok(Some(Work::Request(other))),
                };
                match work {
                    Ok(Some(work)) => {
                        if slow_tx.try_send((env.id, name, work, since)).is_err() {
                            ctl.disconnect();
                            break;
                        }
                        continue;
                    }
                    Ok(None) => Response::Ok,
                    Err(e) => error(e),
                }
            }
            Request::Write { session, data, paste, origin, reply } => match pool.client_input(&session, &data, origin, paste, reply) {
                Ok(()) => Response::Ok,
                Err(e) => error(e),
            },
            Request::Submit { session, data, paste, enter, expect, gate } => {
                match pool.submit_gated(&session, &data, paste, enter, expect, gate) {
                    Ok(None) => Response::Ok,
                    Ok(Some(why)) => Response::Refused { why },
                    Err(e) => error(e),
                }
            }
            Request::SetSessionTheme { session, theme } => match pool.set_theme(&session, theme) {
                Ok(session) => Response::Session { session },
                Err(e) => error(e),
            },
            Request::RenameSession { session, name } => match pool.rename(&session, &name) {
                Ok(session) => Response::Session { session },
                Err(e) => error(e),
            },
            Request::Resize {
                session,
                cols,
                rows,
            } => match pool.resize(&session, cols, rows).await {
                Ok(()) => Response::Ok,
                Err(e) => error(e),
            },
            Request::Subscribe { session } => match pool.get(&session) {
                Some(s) => {
                    // Stop the old stream before the snapshot. Otherwise it can
                    // still send chunks the snapshot already holds.
                    if let Some(old) = subs.remove(&session) {
                        old.abort();
                        let _ = old.await;
                    }
                    let Some(mut out) = attach(&session, &s, &tx).await else { break };
                    let tx = tx.clone();
                    let sid = session.clone();
                    // Weak, so a killed session still drops and closes `out`.
                    let s = Arc::downgrade(&s);
                    let task = tokio::spawn(async move {
                        loop {
                            match out.recv().await {
                                Ok(chunk) => {
                                    let ev = Event::Output {
                                        session: sid.clone(),
                                        data: chunk.data.clone(),
                                        echo: chunk.echo,
                                    };
                                    if tx.send((ServerMessage::Event(ev), Some(chunk.read))).await.is_err() {
                                        break;
                                    }
                                }
                                Err(broadcast::error::RecvError::Lagged(n)) => {
                                    // Lost chunks corrupt the client's screen.
                                    // Redraw it from a fresh snapshot.
                                    tracing::warn!("subscriber to {sid} lagged {n} chunks");
                                    let Some(s) = s.upgrade() else { break };
                                    let Some(rx) = attach(&sid, &s, &tx).await else { break };
                                    out = rx;
                                }
                                Err(broadcast::error::RecvError::Closed) => break,
                            }
                        }
                    });
                    subs.insert(session, task);
                    Response::Ok
                }
                None => Response::Error {
                    message: format!("no such session: {session}"),
                },
            },
            Request::Unsubscribe { session } => {
                if let Some(task) = subs.remove(&session) {
                    task.abort();
                    let _ = task.await;
                }
                Response::Ok
            }
            Request::Watching { session, failure, follows, overdue } => match pool.watching(conn, peer, &session, failure, follows, overdue) {
                Ok(()) => Response::Ok,
                Err(e) => error(e),
            },
            Request::PeekOwner { owner } => {
                pool.peek_owner(conn, owner);
                Response::Ok
            }
            Request::Retire { session } => match pool.retire(&session) {
                Ok(()) => Response::Ok,
                Err(e) => error(e),
            },
            Request::Refolder { from, to } => match pool.refolder(&from, &to) {
                Ok(_) => Response::Ok,
                Err(e) => error(e),
            },
            Request::Rescope { session, scope, name } => match pool.rescope(&session, &scope, &name) {
                Ok(session) => Response::Session { session },
                Err(e) => error(e),
            },
            Request::Seen { session } => match pool.seen(&session) {
                Ok(()) => Response::Ok,
                Err(e) => error(e),
            },
            Request::NeedsYou { session, cause } => match pool.needs_you(&session, cause) {
                Ok(()) => Response::Ok,
                Err(e) => error(e),
            },
            Request::Unblock { session } => match pool.unblock(&session) {
                Ok(()) => Response::Ok,
                Err(e) => error(e),
            },
            Request::Screen { session, rows } => match pool.tail_text(&session, rows as usize) {
                Ok(lines) => Response::Screen { lines },
                Err(e) => error(e),
            },
            Request::Kill { session } => match pool.kill(&session) {
                Ok(()) => Response::Ok,
                Err(e) => error(e),
            },
            Request::ListGroups => Response::Groups {
                groups: pool.list_groups(),
            },
            Request::SaveGroup { group } => match pool.save_group(group) {
                Ok(group) => Response::Group { group },
                Err(e) => error(e),
            },
            Request::DeleteGroup { group } => match pool.delete_group(&group) {
                Ok(()) => Response::Ok,
                Err(e) => error(e),
            },
            Request::OrderGroups { groups } => match pool.order_groups(&groups) {
                Ok(()) => Response::Ok,
                Err(e) => error(e),
            },
        };

        if let Some(ms) = slow_ms(since) {
            tracing::debug!("request {name} took {ms} ms");
        }
        let reply = Reply {
            id: env.id,
            response,
        };
        if ctl.send(ServerMessage::Reply(reply)).is_err() {
            break;
        }
    }

    for (_, task) in subs {
        task.abort();
    }
    for task in logs {
        task.abort();
    }
    crate::events::gone(conn);
    events_task.abort();
    // Answer what is still queued before the writer closes.
    if ctl.dropped.load(Ordering::Acquire) { slow_task.abort(); }
    drop(slow_tx);
    let _ = slow_task.await;
    drop(tx);
    drop(ctl);
    drop(log_tx);
    let _ = writer.await;
    Ok(())
}

/// Answers one request of the event log. With an open, also what to follow.
async fn answer_events(conn: u64, request: Request) -> (Response, Option<(Option<String>, crate::events::Opened)>) {
    let error = |message: String| Response::Error { message };
    match request {
        Request::EventsOpen { sub, after } => match crate::events::open(conn, sub.clone(), after).await {
            Ok(o) => {
                let response = Response::EventsOpened { log: o.log.clone(), head: o.head, oldest: o.oldest, cursor: o.cursor, state: o.state.into() };
                (response, Some((sub, o)))
            }
            Err(e) => (error(e), None),
        },
        Request::EventsAck { sub, seq } => match crate::events::ack(conn, sub, seq).await {
            Ok(()) => (Response::Ok, None),
            Err(e) => (error(e), None),
        },
        Request::EventsRead { after, limit, task } => {
            let limit = limit.map_or(skiff_core::events::READ_MAX, |n| n as usize);
            match crate::events::read(after, limit, task, None).await {
                Ok(p) => (Response::EventsPage { log: p.log, head: p.head, oldest: p.oldest, oldest_at: p.oldest_at, events: p.events }, None),
                Err(e) => (error(e), None),
            }
        }
        Request::EventsStatus => (Response::EventsStatus { status: crate::events::status().await }, None),
        _ => (error("not a request of the event log".into()), None),
    }
}

/// Queue the snapshot before the caller can forward any output after it.
async fn attach(session: &str, s: &Arc<Session>, tx: &mpsc::Sender<(ServerMessage, Option<Instant>)>) -> Option<broadcast::Receiver<Chunk>> {
    // Limit queued and running snapshots across clients. Dropping the set
    // cancels queued work. A running job keeps its permit until it finishes.
    static SLOTS: Semaphore = Semaphore::const_new(4);
    let job = async {
        let permit = SLOTS.acquire().await.ok()?;
        let s = Arc::clone(s);
        let session = session.to_owned();
        let mut jobs = JoinSet::new();
        jobs.spawn_blocking(move || {
            let _permit = permit;
            let (data, out) = s.attach();
            let info = s.info();
            (Event::Snapshot { session, data, cols: info.cols, rows: info.rows }, out)
        });
        jobs.join_next().await
    };
    let result = tokio::select! {
        biased;
        _ = tx.closed() => return None,
        result = job => result?,
    };
    let (snapshot, out) = result.map_err(|e| tracing::warn!("attach to {session} failed: {e}")).ok()?;
    tx.send((ServerMessage::Event(snapshot), None)).await.ok()?;
    Some(out)
}

fn error(e: anyhow::Error) -> Response {
    Response::Error {
        message: format!("{e:#}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn refuses_a_peer_with_a_different_uid() {
        let (stream, _peer) = UnixStream::pair().unwrap();
        let cred = stream.peer_cred().unwrap();
        assert!(peer_pid(&stream, cred.uid() ^ 1).is_err());
        assert_eq!(peer_pid(&stream, cred.uid()).unwrap(), cred.pid().map(|p| p as u32));
    }
}
