//! Cover art from YouTube Music URLs, cached as files for rugkit's image loader.
//!
//! rugkit decodes images from files (off the UI thread, at the size they're
//! drawn, one shared copy per size). This module turns an artwork URL into
//! such a file: [`path_for`] returns the cached file if it exists, and
//! otherwise queues a download and returns `None`; the window is woken when
//! the file lands so painters ask again. Files live in the user cache folder
//! (`~/Library/Caches/spinwave/art` on macOS) and survive restarts.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use rugkit::WakeHandle;

/// Downloads in flight at once.
const PARALLEL: usize = 6;

#[derive(Clone)]
enum State {
    Pending,
    Ready(PathBuf),
    Failed,
}

struct Shared {
    states: Mutex<HashMap<String, State>>,
    /// Bumped on every finished download.
    version: AtomicU64,
    wake: Mutex<Option<WakeHandle>>,
    tx: tokio::sync::mpsc::UnboundedSender<String>,
}

fn dir() -> Option<PathBuf> {
    Some(crate::paths::cache_home()?.join("spinwave").join("art"))
}

/// Cached file stem for `url`; the extension is the image's real format.
fn stem_for(url: &str) -> Option<PathBuf> {
    let mut h = DefaultHasher::new();
    url.hash(&mut h);
    Some(dir()?.join(format!("{:016x}", h.finish())))
}

/// rugkit's decoder picks the format from the extension, so name files by
/// what their bytes are. JPEG and PNG are what rugkit decodes.
fn extension_for(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if bytes.starts_with(b"\x89PNG") {
        Some("png")
    } else {
        None
    }
}

fn cached_file(url: &str) -> Option<PathBuf> {
    let stem = stem_for(url)?;
    ["jpg", "png"]
        .into_iter()
        .map(|ext| stem.with_extension(ext))
        .find(|p| p.is_file())
}

fn shared() -> &'static Arc<Shared> {
    static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();
    SHARED.get_or_init(|| {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let shared = Arc::new(Shared {
            states: Mutex::new(HashMap::new()),
            version: AtomicU64::new(0),
            wake: Mutex::new(None),
            tx,
        });
        let worker = Arc::clone(&shared);
        let _ = std::thread::Builder::new()
            .name("art-download".into())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                rt.block_on(download_loop(worker, rx));
            });
        shared
    })
}

async fn download_loop(shared: Arc<Shared>, mut rx: tokio::sync::mpsc::UnboundedReceiver<String>) {
    let client = reqwest::Client::new();
    let permits = Arc::new(tokio::sync::Semaphore::new(PARALLEL));
    while let Some(url) = rx.recv().await {
        let Ok(permit) = Arc::clone(&permits).acquire_owned().await else {
            return;
        };
        let client = client.clone();
        let shared = Arc::clone(&shared);
        tokio::spawn(async move {
            let state = match fetch(&client, &url).await {
                Some(path) => State::Ready(path),
                None => State::Failed,
            };
            if let Ok(mut states) = shared.states.lock() {
                states.insert(url, state);
            }
            shared.version.fetch_add(1, Ordering::Relaxed);
            if let Some(w) = shared.wake.lock().ok().and_then(|w| w.clone()) {
                w.wake();
            }
            drop(permit);
        });
    }
}

async fn fetch(client: &reqwest::Client, url: &str) -> Option<PathBuf> {
    let resp = client.get(url).send().await.ok()?.error_for_status().ok()?;
    let bytes = resp.bytes().await.ok()?;
    let path = stem_for(url)?.with_extension(extension_for(&bytes)?);
    std::fs::create_dir_all(path.parent()?).ok()?;
    // Write then rename, so a reader never sees half a file.
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, &bytes).ok()?;
    std::fs::rename(&tmp, &path).ok()?;
    Some(path)
}

/// Wake this window when art finishes downloading.
pub fn set_wake(wake: WakeHandle) {
    if let Ok(mut w) = shared().wake.lock() {
        *w = Some(wake);
    }
}

/// Changes whenever a download finishes.
pub fn version() -> u64 {
    shared().version.load(Ordering::Relaxed)
}

/// The cached file for `url`, or `None` while it downloads (or if it failed).
/// Only `https` URLs are fetched.
pub fn path_for(url: &str) -> Option<PathBuf> {
    if !url.starts_with("https://") {
        return None;
    }
    let shared = shared();
    let mut states = shared.states.lock().ok()?;
    match states.get(url) {
        Some(State::Ready(path)) => return Some(path.clone()),
        Some(State::Pending | State::Failed) => return None,
        None => {}
    }
    if let Some(path) = cached_file(url) {
        states.insert(url.to_string(), State::Ready(path.clone()));
        return Some(path);
    }
    states.insert(url.to_string(), State::Pending);
    let _ = shared.tx.send(url.to_string());
    None
}
