use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::task::{Context, Poll};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Traffic {
    active_connections: AtomicU64,
    uploaded_bytes: AtomicU64,
    downloaded_bytes: AtomicU64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    pub checked_at: Option<i64>,
    pub latency_ms: Option<u64>,
    pub consecutive_failures: u32,
    #[serde(flatten)]
    pub traffic: Arc<Traffic>,
    #[serde(skip)]
    pub checking: Arc<tokio::sync::Mutex<()>>,
}

#[cfg(feature = "cpui-ui")]
impl Traffic {
    pub(crate) fn snapshot(&self) -> (u64, u64, u64) {
        (
            self.active_connections.load(Relaxed),
            self.uploaded_bytes.load(Relaxed),
            self.downloaded_bytes.load(Relaxed),
        )
    }
}

impl Metrics {
    pub fn record(&mut self, healthy: bool, elapsed: std::time::Duration) -> bool {
        self.checked_at = Some(chrono::Utc::now().timestamp_millis());
        self.latency_ms = Some(elapsed.as_millis() as u64);
        self.consecutive_failures = if healthy {
            0
        } else {
            self.consecutive_failures.saturating_add(1)
        };
        self.consecutive_failures == 3
    }
}

// Count payload bytes on the client side, including long-lived connections.
pub struct Metered<T> {
    inner: T,
    counters: Arc<Traffic>,
}

impl<T> Metered<T> {
    pub fn new(inner: T, counters: Arc<Traffic>) -> Self {
        counters.active_connections.fetch_add(1, Relaxed);
        Self { inner, counters }
    }
}

impl<T> Drop for Metered<T> {
    fn drop(&mut self) {
        self.counters.active_connections.fetch_sub(1, Relaxed);
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for Metered<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let result = Pin::new(&mut self.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = result {
            self.counters
                .uploaded_bytes
                .fetch_add((buf.filled().len() - before) as u64, Relaxed);
        }
        result
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Metered<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = result {
            self.counters.downloaded_bytes.fetch_add(n as u64, Relaxed);
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn reports_live_bytes_and_releases_connection_on_drop() {
        let stats = Metrics::default();
        let (mut peer, io) = tokio::io::duplex(64);
        let mut stream = Metered::new(io, stats.traffic.clone());
        peer.write_all(b"ping").await.unwrap();
        stream.read_exact(&mut [0; 4]).await.unwrap();
        stream.write_all(b"hello").await.unwrap();
        let display = serde_json::to_value(&stats).unwrap();
        assert_eq!(display["activeConnections"], 1);
        assert_eq!(display["uploadedBytes"], 4);
        assert_eq!(display["downloadedBytes"], 5);
        drop(stream);
        assert_eq!(stats.traffic.active_connections.load(Relaxed), 0);
    }

    #[test]
    fn alert_fires_once_per_streak() {
        let mut m = Metrics::default();
        let hits = [false, false, false, false, true, false, false, false]
            .map(|ok| m.record(ok, std::time::Duration::from_millis(23)));
        assert_eq!(hits, [false, false, true, false, false, false, false, true]);
        assert_eq!(m.latency_ms, Some(23));
        assert!(m.checked_at.is_some());
    }
}
