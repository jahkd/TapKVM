//! A WebSocket as a byte stream: binary messages in order, each direction on its own.
//! Used at both ends of the tunnel (the box's listener, the app's forwarder), with
//! each end's own WebSocket type mapped to `Vec<u8>` messages by the caller.

use futures_util::{Sink, SinkExt, Stream, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

/// The most bytes in one WebSocket message the pipe sends (TLS records are at most 16 KiB).
pub const CHUNK: usize = 16 * 1024;

/// One end of an in-memory pipe whose other end is pumped to and from the
/// WebSocket. `rx` yields the payloads of binary messages (`None` for any other
/// message, which is skipped; an error or the end closes the pipe); `tx` takes
/// payloads to send. When either side ends, both do.
pub fn pipe<R, W, E>(mut rx: R, mut tx: W) -> DuplexStream
where
    R: Stream<Item = Result<Option<Vec<u8>>, E>> + Unpin + Send + 'static,
    W: Sink<Vec<u8>> + Unpin + Send + 'static,
    E: Send + 'static,
{
    let (ours, theirs) = tokio::io::duplex(4 * CHUNK);
    let (mut r, mut w) = tokio::io::split(ours);
    tokio::spawn(async move {
        let up = async {
            let mut buf = vec![0u8; CHUNK];
            loop {
                match r.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).await.is_err() {
                            return;
                        }
                    }
                }
            }
            let _ = tx.close().await;
        };
        let down = async {
            while let Some(m) = rx.next().await {
                match m {
                    Ok(Some(b)) => {
                        if w.write_all(&b).await.is_err() {
                            return;
                        }
                    }
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
            let _ = w.shutdown().await;
        };
        tokio::select! {
            _ = up => {}
            _ = down => {}
        }
    });
    theirs
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_channel::mpsc;

    /// Bytes go through in order both ways, large writes in pieces of at most CHUNK;
    /// other messages are skipped; the WebSocket's end ends the stream.
    #[tokio::test]
    async fn bytes_go_through_both_ways() {
        let (in_tx, in_rx) = mpsc::unbounded::<Result<Option<Vec<u8>>, ()>>();
        let (out_tx, mut out_rx) = mpsc::unbounded::<Vec<u8>>();
        let mut s = pipe(in_rx, out_tx);
        let big: Vec<u8> = (0..100_000u32).map(|i| i as u8).collect();
        s.write_all(&big).await.unwrap();
        let mut got = Vec::new();
        while got.len() < big.len() {
            let m = out_rx.next().await.unwrap();
            assert!(m.len() <= CHUNK);
            got.extend(m);
        }
        assert_eq!(got, big);
        in_tx.unbounded_send(Ok(Some(b"hello ".to_vec()))).unwrap();
        in_tx.unbounded_send(Ok(None)).unwrap();
        in_tx.unbounded_send(Ok(Some(b"box".to_vec()))).unwrap();
        drop(in_tx);
        let mut back = Vec::new();
        s.read_to_end(&mut back).await.unwrap();
        assert_eq!(back, b"hello box");
    }

    /// An error from the WebSocket closes the stream; nothing more is read.
    #[tokio::test]
    async fn an_error_ends_the_stream() {
        let (in_tx, in_rx) = mpsc::unbounded::<Result<Option<Vec<u8>>, ()>>();
        let (out_tx, _out_rx) = mpsc::unbounded::<Vec<u8>>();
        let mut s = pipe(in_rx, out_tx);
        in_tx.unbounded_send(Ok(Some(b"a".to_vec()))).unwrap();
        in_tx.unbounded_send(Err(())).unwrap();
        in_tx.unbounded_send(Ok(Some(b"never".to_vec()))).unwrap();
        let mut back = Vec::new();
        s.read_to_end(&mut back).await.unwrap();
        assert_eq!(back, b"a");
    }
}
