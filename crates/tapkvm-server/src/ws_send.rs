//! Sending on a WebSocket with a time limit. To a browser or viewer whose
//! network dropped, or that stopped reading, a send waits until the kernel
//! gives up on the connection (3 to 14 minutes on a Pi Zero); meanwhile the
//! task holds its place, its socket, and in the terminal the sign-out and
//! idle checks don't run (D132, 1.0.15).

use axum::extract::ws::Message;
use futures_util::{Sink, SinkExt};
use std::time::Duration;

/// How long one message may take to leave.
pub const SEND_LIMIT: Duration = Duration::from_secs(10);

/// Sends `m` within `SEND_LIMIT`; false when it failed or timed out.
pub async fn send<S: Sink<Message> + Unpin>(ws: &mut S, m: Message) -> bool {
    matches!(tokio::time::timeout(SEND_LIMIT, ws.send(m)).await, Ok(Ok(())))
}

/// A last message (a close, or why the connection ends): a short wait only,
/// the connection ends anyway.
pub async fn close<S: Sink<Message> + Unpin>(ws: &mut S, m: Message) {
    let _ = tokio::time::timeout(Duration::from_secs(2), ws.send(m)).await;
}
