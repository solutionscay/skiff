//! One follower of the log on a connection: it reads a page from the file,
//! waits for the socket to take it, and reads the next. A slow consumer
//! falls behind in the log, never in skiffd's memory.

use skiff_core::{
    events::{LogMessage, PAGE},
    protocol::ServerMessage,
};
use tokio::sync::mpsc;

use super::{news, read, Opened};

/// Pushes the pages after `opened.cursor` to `out` until the connection
/// ends or another connection takes the name.
pub async fn follow(conn: u64, sub: Option<String>, opened: Opened, out: mpsc::Sender<ServerMessage>) {
    let Some(mut news) = news() else { return };
    let mut cursor = opened.cursor;
    let holder = sub.clone().map(|name| (name, conn, opened.epoch));
    loop {
        // Marked seen before the read: a commit after it wakes the wait below.
        news.borrow_and_update();
        match read(cursor, PAGE, Vec::new(), holder.clone()).await {
            Ok(page) if !page.events.is_empty() => {
                cursor = page.events.last().map_or(cursor, |e| e.seq);
                let msg = ServerMessage::Log(LogMessage::Log { sub: sub.clone(), events: page.events });
                if out.send(msg).await.is_err() {
                    return;
                }
            }
            Ok(_) => {
                if news.changed().await.is_err() {
                    return;
                }
            }
            Err(_) => {
                let _ = out.send(ServerMessage::Log(LogMessage::LogClosed { sub })).await;
                return;
            }
        }
    }
}
