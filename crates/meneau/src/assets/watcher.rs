use super::{AssetId, AssetKind, ReloadError};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, SystemTime},
};

static NEXT: AtomicU64 = AtomicU64::new(1);
type Content = Result<Arc<[u8]>, String>;

/// A stable file observation. A newer observation supersedes any copy still
/// in flight, including while the UI is compiling a shader.
#[derive(Clone, Debug)]
pub struct AssetChange {
    pub(super) asset: AssetId,
    pub(super) kind: AssetKind,
    pub(super) path: PathBuf,
    pub(super) content: Content,
    pub(super) sequence: u64,
    pub(super) latest: Arc<Mutex<u64>>,
}

impl AssetChange {
    /// Registration to invalidate on success.
    pub fn asset(&self) -> AssetId {
        self.asset
    }
    /// Registered input type.
    pub fn kind(&self) -> AssetKind {
        self.kind
    }
    /// Source path, including for a temporarily missing file.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[derive(PartialEq)]
struct Sample {
    stamp: Option<(u64, Option<SystemTime>)>,
    // Compare bytes as well as metadata: even equal-length, equal-mtime
    // replacements must be observable, without any risk of a hash collision.
    content: Content,
}

fn read(path: &Path) -> std::io::Result<Option<Sample>> {
    let stamp = || {
        let m = fs::metadata(path)?;
        if !m.is_file() {
            return Err(std::io::Error::other("asset must be a regular file"));
        }
        Ok((m.len(), m.modified().ok()))
    };
    let before = stamp()?;
    let bytes = fs::read(path)?;
    if before != stamp()? || bytes.len() as u64 != before.0 {
        return Ok(None);
    }
    Ok(Some(Sample {
        stamp: Some(before),
        content: Ok(bytes.into()),
    }))
}

struct File {
    asset: AssetId,
    kind: AssetKind,
    path: PathBuf,
    pending: Option<Sample>,
    published: Option<Content>,
    latest: Arc<Mutex<u64>>,
}

impl File {
    fn sample(&mut self) -> Option<AssetChange> {
        let next = read(&self.path).unwrap_or_else(|error| {
            Some(Sample {
                stamp: None,
                content: Err(error.to_string()),
            })
        });
        // Metadata changing mid-read or a new payload restarts the debounce.
        if next != self.pending {
            let mut latest = self.latest.lock().unwrap_or_else(|e| e.into_inner());
            if self.pending.as_ref().map(|s| &s.content) != next.as_ref().map(|s| &s.content) {
                *latest += 1;
                self.published = None;
            }
            self.pending = next;
            return None;
        }
        let content = &self.pending.as_ref()?.content;
        if self.published.as_ref() == Some(content) {
            return None;
        }
        self.published = Some(content.clone());
        Some(AssetChange {
            asset: self.asset,
            kind: self.kind,
            path: self.path.clone(),
            content: content.clone(),
            sequence: *self.latest.lock().unwrap_or_else(|e| e.into_inner()),
            latest: self.latest.clone(),
        })
    }
}

/// Explicit, opt-in polling of regular local files. A candidate is published
/// only after two matching observations, including the initial read.
#[derive(Default)]
pub struct AssetWatcher {
    files: Vec<File>,
}

impl AssetWatcher {
    /// An empty watcher with no running threads.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an independent registration. Missing files are retried each tick.
    pub fn watch(&mut self, kind: AssetKind, path: impl Into<PathBuf>) -> AssetId {
        let asset = AssetId(NEXT.fetch_add(1, Ordering::Relaxed));
        self.files.push(File {
            asset,
            kind,
            path: path.into(),
            pending: None,
            published: None,
            latest: Arc::default(),
        });
        asset
    }

    /// Takes one synchronous sample. Stable I/O errors are delivered with
    /// their asset identity so healthy registrations continue to progress.
    pub fn poll_now(&mut self) -> Result<Vec<AssetChange>, ReloadError> {
        Ok(self.files.iter_mut().filter_map(File::sample).collect())
    }

    /// Starts a scoped worker with one pending update per registration.
    /// The minimum interval is one millisecond. Dropping the handle wakes
    /// the worker immediately, even during a long polling interval.
    pub fn start(mut self, interval: Duration) -> Result<WatchHandle, ReloadError> {
        let interval = interval.max(Duration::from_millis(1));
        let (stop, receiver) = mpsc::channel();
        let pending = Arc::new(Mutex::new(BTreeMap::new()));
        let queue = pending.clone();
        let thread = thread::Builder::new()
            .name("meneau-assets".into())
            .spawn(move || {
                loop {
                    if let Ok(changes) = self.poll_now()
                        && !changes.is_empty()
                    {
                        let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
                        for change in changes {
                            queue.insert(change.asset(), change);
                        }
                    }
                    if !matches!(
                        receiver.recv_timeout(interval),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            })
            .map_err(|_| ReloadError::Io)?;
        Ok(WatchHandle {
            stop,
            thread: Some(thread),
            pending,
        })
    }
}

/// Lifetime of a polling worker. Contains no application or window reference.
#[must_use]
pub struct WatchHandle {
    stop: mpsc::Sender<()>,
    thread: Option<thread::JoinHandle<()>>,
    pending: Arc<Mutex<BTreeMap<AssetId, AssetChange>>>,
}

impl WatchHandle {
    /// Takes the latest observed update of each changed registration.
    pub fn drain(&self) -> Vec<AssetChange> {
        std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()))
            .into_values()
            .collect()
    }
}

impl Drop for WatchHandle {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
