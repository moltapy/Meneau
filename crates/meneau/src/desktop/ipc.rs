//! Local diagnostic transport with bounded queues on both sides.
pub use crate::devtools::Sample;
use crate::devtools::{FrameTraceRecord, PROTOCOL};
#[cfg(test)]
use crate::kernel::WindowKey;
use concurrent_queue::ConcurrentQueue;
use std::{
    io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    runtime::{Builder, Runtime},
    sync::{Notify, oneshot},
    time::timeout,
};

struct Ring {
    frames: ConcurrentQueue<Sample>,
    dropped: AtomicU64,
    ready: Notify,
}
impl Ring {
    fn new(capacity: usize) -> io::Result<Arc<Self>> {
        if !(1..=4096).contains(&capacity) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "capacity must be 1..=4096",
            ));
        }
        Ok(Arc::new(Self {
            frames: ConcurrentQueue::bounded(capacity),
            dropped: AtomicU64::new(0),
            ready: Notify::new(),
        }))
    }
    fn push(&self, s: Sample) {
        if matches!(self.frames.force_push(s), Ok(Some(_))) {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
        self.ready.notify_one();
    }
}
fn address(name: &str) -> io::Result<PathBuf> {
    if name.is_empty()
        || name.len() > 40
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a local diagnostic name",
        ));
    }
    #[cfg(windows)]
    let path = PathBuf::from(format!(r"\\.\pipe\meneau-{name}"));
    #[cfg(unix)]
    let path = std::env::temp_dir()
        .join(format!("meneau-{name}"))
        .join("v1");
    Ok(path)
}
fn runtime() -> io::Result<Runtime> {
    Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
}
struct Worker {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Worker {
    fn start(rt: Runtime, task: impl Future<Output = ()> + Send + 'static) -> io::Result<Self> {
        let (tx, rx) = oneshot::channel();
        let thread = std::thread::Builder::new()
            .name("frame-transport".into())
            .spawn(move || {
                let job = rt.spawn(task);
                let _ = rt.block_on(rx);
                job.abort();
            })?;
        Ok(Self {
            stop: Some(tx),
            thread: Some(thread),
        })
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Explicitly started, local, single-observer diagnostic server.
pub struct Server {
    ring: Arc<Ring>,
    _worker: Worker,
    #[cfg(unix)]
    _endpoint: Endpoint,
}
#[cfg(unix)]
struct Endpoint(PathBuf);
#[cfg(unix)]
impl Drop for Endpoint {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        if let Some(dir) = self.0.parent() {
            let _ = std::fs::remove_dir(dir);
        }
    }
}
impl Server {
    /// Listen on a local pipe or a private Unix socket directory. No TCP fallback.
    pub fn listen(name: &str, capacity: usize) -> io::Result<Self> {
        let path = address(name)?;
        let ring = Ring::new(capacity)?;
        let rt = runtime()?;
        let owner = ring.clone();
        #[cfg(windows)]
        let worker = {
            let mut pipe = {
                let _entered = rt.enter();
                tokio::net::windows::named_pipe::ServerOptions::new()
                    .first_pipe_instance(true)
                    .reject_remote_clients(true)
                    .access_inbound(false)
                    .create(path)?
            };
            Worker::start(rt, async move {
                while pipe.connect().await.is_ok() {
                    let _ = send(&mut pipe, &owner).await;
                    let _ = pipe.disconnect();
                }
            })?
        };
        #[cfg(unix)]
        let (worker, endpoint) = {
            use std::os::unix::fs::DirBuilderExt;
            let dir = path
                .parent()
                .ok_or_else(|| io::Error::other("missing endpoint directory"))?;
            std::fs::DirBuilder::new().mode(0o700).create(dir)?;
            let endpoint = Endpoint(path);
            let listener = {
                let _entered = rt.enter();
                tokio::net::UnixListener::bind(&endpoint.0)?
            };
            (
                Worker::start(rt, async move {
                    while let Ok((mut stream, _)) = listener.accept().await {
                        let _ = send(&mut stream, &owner).await;
                    }
                })?,
                endpoint,
            )
        };
        Ok(Self {
            ring,
            _worker: worker,
            #[cfg(unix)]
            _endpoint: endpoint,
        })
    }
    /// Record a frame without blocking on serialization, pipe writes or the client.
    pub fn observe(&self, t: &FrameTraceRecord) {
        self.record(t, None)
    }
    /// Attach a bounded, redacted geometry sample from the same window.
    pub fn observe_tree(&self, k: &crate::kernel::Kernel, t: &FrameTraceRecord) {
        self.record(t, crate::devtools::Detail::capture(k, t))
    }
    fn record(&self, t: &FrameTraceRecord, detail: Option<crate::devtools::Detail>) {
        let d = &t.diagnostics;
        self.ring.push(Sample {
            window: t.window,
            frame: t.frame_id,
            projections: d.regions_reprojected,
            reconciled: d.nodes_reconciled,
            layout: d.nodes_laid_out,
            painted: d.paint_slots_patched,
            rejected: d.rejected.len(),
            timings: d.timings_us.clone(),
            detail,
            dropped: 0,
        });
    }
    /// Number overwritten while no reader was keeping up.
    pub fn dropped(&self) -> u64 {
        self.ring.dropped.load(Ordering::Relaxed)
    }
}
async fn send(stream: &mut (impl AsyncWrite + Unpin), ring: &Ring) -> io::Result<()> {
    loop {
        let mut line = if let Ok(mut sample) = ring.frames.pop() {
            sample.dropped = ring.dropped.load(Ordering::Relaxed);
            serde_json::to_vec(&(PROTOCOL, sample))?
        } else {
            if timeout(Duration::from_millis(500), ring.ready.notified())
                .await
                .is_ok()
            {
                continue;
            }
            Vec::new()
        };
        line.push(b'\n');
        timeout(Duration::from_secs(1), stream.write_all(&line)).await??;
    }
}
/// A read-only subscriber. Closing drops queued frames and terminates its reader.
pub struct Client {
    ring: Arc<Ring>,
    _worker: Worker,
}
impl Client {
    /// Connect once. A disconnected observer can explicitly reconnect.
    pub fn connect(name: &str, capacity: usize) -> io::Result<Self> {
        let path = address(name)?;
        let ring = Ring::new(capacity)?;
        let rt = runtime()?;
        #[cfg(windows)]
        let stream = {
            let _entered = rt.enter();
            tokio::net::windows::named_pipe::ClientOptions::new()
                .write(false)
                .open(path)?
        };
        #[cfg(unix)]
        let stream = rt.block_on(tokio::net::UnixStream::connect(path))?;
        let owner = ring.clone();
        let worker = Worker::start(rt, async move {
            let _ = receive(stream, &owner).await;
            owner.frames.close();
        })?;
        Ok(Self {
            ring,
            _worker: worker,
        })
    }
    /// Pop the oldest pending frame, if any.
    pub fn try_next(&self) -> Option<Sample> {
        self.ring.frames.pop().ok()
    }
    /// True after EOF or a rejected protocol packet.
    pub fn disconnected(&self) -> bool {
        self.ring.frames.is_closed()
    }
    /// Locally overwritten samples.
    pub fn dropped(&self) -> u64 {
        self.ring.dropped.load(Ordering::Relaxed)
    }
}
async fn receive(stream: impl AsyncRead + Unpin, ring: &Ring) -> io::Result<()> {
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = (&mut reader)
            .take(4096)
            .read_until(b'\n', &mut line)
            .await?;
        if n == 0 {
            return Ok(());
        }
        if n == 1 && line == b"\n" {
            continue;
        }
        if line.last() != Some(&b'\n') {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let (version, s): (String, Sample) = serde_json::from_slice(&line)?;
        if version != PROTOCOL {
            return Err(io::ErrorKind::InvalidData.into());
        }
        ring.push(s);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_read_only_round_trip() {
        assert!(Server::listen("../bad", 1).is_err());
        assert!(Server::listen("bad", 0).is_err());
        let name = format!("test-{}", std::process::id());
        let server = Server::listen(&name, 2).unwrap();
        assert!(Server::listen(&name, 1).is_err());
        for frame_id in 1..=100 {
            let mut t = FrameTraceRecord {
                window: WindowKey(1),
                frame_id,
                diagnostics: Default::default(),
            };
            t.diagnostics.full_damage_reason = Some("redacted text".into());
            server.observe(&t);
        }
        assert_eq!(server.dropped(), 98);
        let c = Client::connect(&name, 8).unwrap();
        for expected in [99, 100] {
            let s = (0..300)
                .find_map(|_| {
                    std::thread::sleep(Duration::from_millis(5));
                    c.try_next()
                })
                .unwrap();
            assert_eq!(s.frame, expected);
            assert_eq!(s.dropped, 98);
            assert!(!serde_json::to_string(&s).unwrap().contains("redacted text"));
        }
        drop(server);
        drop(c);
        drop(Server::listen(&name, 1).unwrap());
    }
    #[test]
    fn rejects_foreign_or_oversized_packets() {
        let ring = Ring::new(1).unwrap();
        let rt = runtime().unwrap();
        for packet in [vec![b'x'; 4097], b"[\"v2\",{}]\n".to_vec()] {
            assert!(rt.block_on(receive(packet.as_slice(), &ring)).is_err());
        }
    }
}
