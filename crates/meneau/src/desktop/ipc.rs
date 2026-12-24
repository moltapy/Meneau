//! Local diagnostic transport with bounded queues on both sides.
pub use crate::devtools::Sample;
use crate::devtools::{FrameTraceRecord, PAGE_LIMIT, PROTOCOL, TREE_LIMIT, TreeSnapshot};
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
    trees: ConcurrentQueue<TreeSnapshot>,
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
            trees: ConcurrentQueue::bounded(8),
            dropped: AtomicU64::new(0),
            ready: Notify::new(),
        }))
    }
    fn tree(&self, s: TreeSnapshot) {
        let _ = self.trees.force_push(s);
        self.ready.notify_one();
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
        let mut recent = Recent::default();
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
                    let _ = send(&mut pipe, &owner, &mut recent).await;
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
                        let _ = send(&mut stream, &owner, &mut recent).await;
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
    /// Opt into a separate, bounded topology snapshot when geometry or projections change.
    /// Retain the lighter observe_tree path for per-frame timeline samples alone.
    pub fn observe_workspace(&self, k: &crate::kernel::Kernel, t: &FrameTraceRecord) {
        if k.window() != t.window {
            return;
        }
        let d = &t.diagnostics;
        if (t.frame_id == 1 || d.regions_reprojected != 0 || d.layout_passes != 0)
            && let Some(tree) = TreeSnapshot::capture(k, t)
        {
            self.ring.tree(tree);
        }
        self.observe_tree(k, t);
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
            viewports: d.viewports.iter().take(3).copied().collect(),
            detail,
            dropped: 0,
        });
    }
    /// Number overwritten while no reader was keeping up.
    pub fn dropped(&self) -> u64 {
        self.ring.dropped.load(Ordering::Relaxed)
    }
}
// Owned solely by the transport worker. An idle target need not render a new
// frame when the observer reconnects or disconnects mid-snapshot.
#[derive(Default)]
struct Recent {
    trees: std::collections::VecDeque<TreeSnapshot>,
    frame: Option<Sample>,
}
async fn packet(stream: &mut (impl AsyncWrite + Unpin), mut line: Vec<u8>) -> io::Result<()> {
    if line.len() >= 4096 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    line.push(b'\n');
    timeout(Duration::from_secs(1), stream.write_all(&line)).await??;
    Ok(())
}
async fn send_tree(stream: &mut (impl AsyncWrite + Unpin), tree: &TreeSnapshot) -> io::Result<()> {
    for page in tree.pages() {
        packet(stream, serde_json::to_vec(&(PROTOCOL, page))?).await?;
    }
    Ok(())
}
async fn send(
    stream: &mut (impl AsyncWrite + Unpin),
    ring: &Ring,
    recent: &mut Recent,
) -> io::Result<()> {
    if ring.frames.is_empty()
        && let Some(frame) = &recent.frame
    {
        packet(stream, serde_json::to_vec(&(PROTOCOL, frame))?).await?;
    }
    for tree in &recent.trees {
        send_tree(stream, tree).await?;
    }
    loop {
        if let Ok(tree) = ring.trees.pop() {
            recent.trees.retain(|t| t.window != tree.window);
            recent.trees.push_front(tree);
            recent.trees.truncate(8);
            send_tree(stream, &recent.trees[0]).await?;
        }
        if let Ok(mut sample) = ring.frames.pop() {
            sample.dropped = ring.dropped.load(Ordering::Relaxed);
            packet(
                stream,
                serde_json::to_vec(&(PROTOCOL, recent.frame.insert(sample)))?,
            )
            .await?;
        } else if ring.trees.is_empty()
            && timeout(Duration::from_millis(500), ring.ready.notified())
                .await
                .is_err()
        {
            timeout(Duration::from_secs(1), stream.write_all(b"\n")).await??;
        }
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
    /// Pop a complete tree. Its frame identifier is independent of timeline navigation.
    pub fn try_tree(&self) -> Option<TreeSnapshot> {
        self.ring.trees.pop().ok()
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
    let mut pending: Option<TreeSnapshot> = None;
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = (&mut reader)
            .take(4096)
            .read_until(b'\n', &mut line)
            .await?;
        if n == 0 {
            if pending.is_some() {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            return Ok(());
        }
        if n == 1 && line == b"\n" {
            continue;
        }
        if line.last() != Some(&b'\n') {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if let Ok((version, s)) = serde_json::from_slice::<(String, Sample)>(&line) {
            if version != PROTOCOL || pending.is_some() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            ring.push(s);
            continue;
        }
        let (version, mut page): (String, TreeSnapshot) = serde_json::from_slice(&line)?;
        let limit = page.total.min(TREE_LIMIT);
        if version != PROTOCOL
            || page.rows.is_empty()
            || page.rows.len() > PAGE_LIMIT
            || page.start.saturating_add(page.rows.len()) > limit
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if let Some(tree) = pending.as_mut() {
            if (
                tree.window,
                tree.frame,
                tree.total,
                tree.size,
                tree.rows.len(),
            ) != (page.window, page.frame, page.total, page.size, page.start)
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            tree.rows.append(&mut page.rows);
        } else if page.start == 0 {
            pending = Some(page);
        } else {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if pending.as_ref().is_some_and(|t| t.rows.len() == limit)
            && let Some(tree) = pending.take()
        {
            ring.tree(tree);
        }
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
    fn snapshot(count: usize) -> TreeSnapshot {
        use crate::kernel::*;
        let mut k = Kernel::new(WindowKey(2), Size::new(400., 260.));
        let mut a = DescriptionArena::default();
        let children = (0..count)
            .map(|i| {
                let mut d = NodeDesc::new(WidgetKind::Text).at(Rect::new(i as f32, 2., 33., 21.));
                d.props.name = Some("private label".into());
                d.props.text = "private document".into();
                a.push(d, [])
            })
            .collect::<Vec<_>>();
        let root = a.push(NodeDesc::new(WidgetKind::Container), children);
        k.project(&a, root, false).unwrap();
        let f = k.prepare_frame().unwrap();
        k.acknowledge_frame(f.token);
        TreeSnapshot::capture(&k, &f.trace).unwrap()
    }
    #[test]
    fn idle_reconnect_replays_last_sample_and_complete_tree() {
        let name = format!("idle-{}", std::process::id());
        let server = Server::listen(&name, 2).unwrap();
        let tree = snapshot(32);
        server.observe(&FrameTraceRecord {
            window: tree.window,
            frame_id: tree.frame,
            diagnostics: Default::default(),
        });
        server.ring.tree(tree);
        for _ in 0..2 {
            let c = (0..300)
                .find_map(|_| {
                    std::thread::sleep(Duration::from_millis(5));
                    Client::connect(&name, 8).ok()
                })
                .unwrap();
            let t = (0..300)
                .find_map(|_| {
                    std::thread::sleep(Duration::from_millis(5));
                    c.try_tree()
                })
                .unwrap();
            assert_eq!(t.rows.len(), 33);
            let s = (0..300)
                .find_map(|_| {
                    std::thread::sleep(Duration::from_millis(5));
                    c.try_next()
                })
                .unwrap();
            assert_eq!((s.window, s.frame), (t.window, t.frame));
        }
    }
    fn packet(page: &TreeSnapshot) -> Vec<u8> {
        let mut line = serde_json::to_vec(&(PROTOCOL, page)).unwrap();
        assert!(line.len() < 4096);
        assert!(!String::from_utf8_lossy(&line).contains("private"));
        line.push(b'\n');
        line
    }
    #[test]
    fn topology_pages_are_redacted_ordered_bounded_and_atomic() {
        let tree = snapshot(32);
        let rt = runtime().unwrap();
        let ring = Ring::new(1).unwrap();
        let pages = tree.pages().collect::<Vec<_>>();
        assert_eq!(pages.len(), 6);
        let wire = pages.iter().flat_map(packet).collect::<Vec<_>>();
        rt.block_on(receive(wire.as_slice(), &ring)).unwrap();
        let snapshot = ring.trees.pop().unwrap();
        assert_eq!(snapshot.rows.len(), 33);
        assert_eq!(
            snapshot.rows.last().unwrap().parent,
            Some(snapshot.rows[0].id)
        );
        assert_eq!(snapshot.rows[32].bounds, [31, 2, 33, 21]);
        assert_eq!(snapshot.rows[32].constraints[0][0].to_string(), "33.0px");
        let mut wrong = pages[1].clone();
        wrong.frame += 1;
        for wire in [
            packet(&pages[0]),
            packet(&pages[1]),
            [packet(&pages[0]), packet(&pages[2])].concat(),
            [packet(&pages[0]), packet(&wrong)].concat(),
        ] {
            assert!(rt.block_on(receive(wire.as_slice(), &ring)).is_err());
            assert!(ring.trees.is_empty());
        }
        for _ in 0..12 {
            ring.tree(tree.clone());
        }
        assert_eq!(ring.trees.len(), 8);
        assert_eq!(ring.dropped.load(Ordering::Relaxed), 0);
    }
    #[test]
    fn topology_caps_work_even_for_a_wide_root() {
        let tree = snapshot(TREE_LIMIT + 70);
        assert_eq!(tree.total, TREE_LIMIT + 71);
        assert_eq!(tree.rows.len(), TREE_LIMIT);
        assert!(tree.rows.iter().skip(1).all(|row| row.depth == 1));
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
