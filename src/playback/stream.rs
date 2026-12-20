//! The current song's bytes, loaded ahead in the background.
//!
//! A song is fetched in small pieces: first the one being decoded, then the
//! ones after it, then the ones before. Pieces stay in memory (up to
//! [`WINDOW`] around the playing position) so jumping to any of them needs no
//! network. They're dropped with the song and never written anywhere, and the
//! URL is never logged.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use bytes::Bytes;
use tokio::task::AbortHandle;

use super::{classify_stream_status, PlaybackError, StreamTicket};

/// Bytes per request: about 8 s of 128 kbps audio.
const PIECE: u64 = 128 * 1024;
/// Most pieces held: 10 MiB, over 10 minutes of 128 kbps audio.
const WINDOW: usize = 80;
/// Requests running at once while loading ahead.
const PARALLEL: usize = 3;
/// Waits before the retries of a failed request.
const RETRIES: [Duration; 5] = [
    Duration::from_millis(150),
    Duration::from_millis(500),
    Duration::from_millis(1500),
    Duration::from_secs(4),
    Duration::from_secs(8),
];

/// An address refused this soon after it was new hasn't expired: YouTube won't
/// serve the rest of the song this way, and asking again is pointless.
const FRESH: Duration = Duration::from_secs(600);

/// A wish to play from `at_ms`. The newest one wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Request {
    pub id: u32,
    pub at_ms: u32,
}

/// Why a read gave no bytes.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Halt {
    /// A newer [`Request`] came in, or the song was closed.
    Interrupted,
    Failed(PlaybackError),
}

struct State {
    pieces: BTreeMap<u64, Bytes>,
    loading: BTreeMap<u64, AbortHandle>,
    failed: BTreeMap<u64, PlaybackError>,
    /// Song length in bytes, once a response told it.
    len: Option<u64>,
    /// The piece being read.
    cursor: u64,
    /// A piece that will be read right after it.
    next: u64,
    request: Request,
    closed: bool,
}

/// Where the song is. Addresses expire, for example during a long pause.
struct Address {
    url: String,
    renewals: usize,
    renewed: Option<Instant>,
}

/// Asks for a new address of the same song.
type Renewer = Box<dyn Fn() -> NewUrl + Send + Sync>;
type NewUrl = Pin<Box<dyn Future<Output = Option<String>> + Send>>;

pub(super) struct SongStream {
    address: tokio::sync::Mutex<Address>,
    renewer: Option<Renewer>,
    agent: String,
    state: Mutex<State>,
    changed: Condvar,
}

/// One connection pool and one thread for every song.
fn network() -> Option<&'static (tokio::runtime::Runtime, reqwest::Client)> {
    static NETWORK: OnceLock<Option<(tokio::runtime::Runtime, reqwest::Client)>> = OnceLock::new();
    NETWORK
        .get_or_init(|| {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("song-loader")
                .enable_all()
                .build()
                .ok()?;
            let client = reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(20))
                .build()
                .ok()?;
            Some((runtime, client))
        })
        .as_ref()
}

/// The pieces worth holding around `cursor`, most urgent first: onwards from
/// it, with every third one from behind so a jump back stays in memory.
fn wanted(cursor: u64, count: u64) -> Vec<u64> {
    let mut ahead = cursor..count;
    let mut behind = (0..cursor.min(count)).rev();
    let mut order = Vec::with_capacity(WINDOW.min(count as usize));
    while order.len() < WINDOW {
        let next = if order.len() % 3 == 2 {
            behind.next().or_else(|| ahead.next())
        } else {
            ahead.next().or_else(|| behind.next())
        };
        match next {
            Some(piece) => order.push(piece),
            None => break,
        }
    }
    order
}

impl SongStream {
    /// Starts loading at once, on the network thread.
    pub(super) fn open(ticket: &StreamTicket, request: Request) -> Arc<Self> {
        // Only the guest player can be asked again from here.
        let renewer = ticket.is_guest().then(|| {
            let id = ticket.video_id().to_string();
            Box::new(move || {
                let id = id.clone();
                Box::pin(async move { super::renew_guest_url(&id).await }) as NewUrl
            }) as Renewer
        });
        let (url, agent) = (ticket.stream_url(), ticket.user_agent());
        Self::load(url, agent, &ticket.prefetched(), renewer, request)
    }

    fn load(
        url: &str,
        agent: &str,
        start: &Bytes,
        renewer: Option<Renewer>,
        request: Request,
    ) -> Arc<Self> {
        // Whole pieces only; a shorter rest is fetched again.
        let pieces = (0..start.len() as u64 / PIECE)
            .map(|i| (i, start.slice((i * PIECE) as usize..((i + 1) * PIECE) as usize)))
            .collect();
        let stream = Arc::new(Self {
            address: tokio::sync::Mutex::new(Address { url: url.to_string(), renewals: 0, renewed: None }),
            renewer,
            agent: agent.to_string(),
            state: Mutex::new(State {
                pieces,
                loading: BTreeMap::new(),
                failed: BTreeMap::new(),
                len: None,
                cursor: 0,
                next: 0,
                request,
                closed: false,
            }),
            changed: Condvar::new(),
        });
        stream.plan(&mut stream.lock());
        stream
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The newest request, or `None` once the song is closed.
    pub(super) fn request(&self) -> Option<Request> {
        let state = self.lock();
        (!state.closed).then_some(state.request)
    }

    /// Play from somewhere else. Interrupts whatever serves the old request.
    pub(super) fn ask(&self, request: Request) {
        self.lock().request = request;
        self.changed.notify_all();
    }

    /// Stop loading and free the bytes.
    pub(super) fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        for task in std::mem::take(&mut state.loading).into_values() {
            task.abort();
        }
        state.pieces.clear();
        self.changed.notify_all();
    }

    /// Sleep until `request` is superseded or the song is closed, for at most
    /// `timeout`.
    pub(super) fn rest(&self, request: Request, timeout: Duration) {
        let until = Instant::now() + timeout;
        let mut state = self.lock();
        while !state.closed && state.request == request {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// The bytes at `first` and then `second` are needed now: fetch both at
    /// once if they're missing. Returns whether both are in memory.
    pub(super) fn expect(self: &Arc<Self>, first: u64, second: u64) -> bool {
        let mut state = self.lock();
        (state.cursor, state.next) = (first / PIECE, second / PIECE);
        // What failed while loading ahead may work by now.
        state.failed.clear();
        self.plan(&mut state);
        state.pieces.contains_key(&state.cursor) && state.pieces.contains_key(&state.next)
    }

    /// Whether the byte at `at` is in memory.
    #[cfg(test)]
    pub(super) fn has(&self, at: u64) -> bool {
        self.lock().pieces.contains_key(&(at / PIECE))
    }

    /// Fill `out` from byte `at`, waiting for the network if needed.
    pub(super) fn read(self: &Arc<Self>, request: Request, at: u64, out: &mut [u8]) -> Result<(), Halt> {
        let mut done = 0;
        while done < out.len() {
            let at = at + done as u64;
            let piece = self.piece(request, at / PIECE)?;
            let from = (at % PIECE) as usize;
            let bytes = piece.get(from..).filter(|b| !b.is_empty());
            let bytes = bytes.ok_or(Halt::Failed(PlaybackError::Transport))?;
            let n = bytes.len().min(out.len() - done);
            out[done..done + n].copy_from_slice(&bytes[..n]);
            done += n;
        }
        Ok(())
    }

    fn piece(self: &Arc<Self>, request: Request, index: u64) -> Result<Bytes, Halt> {
        let mut state = self.lock();
        if state.cursor != index {
            state.cursor = index;
            state.failed.remove(&index);
            self.plan(&mut state);
        }
        loop {
            if state.closed || state.request != request {
                return Err(Halt::Interrupted);
            }
            if let Some(bytes) = state.pieces.get(&index) {
                return Ok(bytes.clone());
            }
            if let Some(error) = state.failed.remove(&index) {
                return Err(Halt::Failed(error));
            }
            if state.len.is_some_and(|len| index * PIECE >= len) {
                return Err(Halt::Failed(PlaybackError::Transport));
            }
            // Not on its way after an earlier failure: ask again.
            if !state.loading.contains_key(&index) {
                self.plan(&mut state);
            }
            state = self.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Drop what's out of the window and start the requests that are due.
    fn plan(self: &Arc<Self>, state: &mut State) {
        if state.closed {
            return;
        }
        // Until a response tells the length, look only a little ahead.
        let count = state.len.map_or(state.cursor + 3, |len| len.div_ceil(PIECE));
        let wanted = wanted(state.cursor, count);
        state.pieces.retain(|i, _| wanted.contains(i));
        state.loading.retain(|i, task| {
            let keep = wanted.contains(i);
            if !keep {
                task.abort();
            }
            keep
        });
        for index in wanted {
            let known = state.pieces.contains_key(&index)
                || state.loading.contains_key(&index)
                || state.failed.contains_key(&index);
            // What's being read never queues behind the rest.
            let urgent = index == state.cursor || index == state.next;
            if known || (state.loading.len() >= PARALLEL && !urgent) {
                continue;
            }
            match network() {
                Some((runtime, client)) => {
                    let task = runtime.spawn(Arc::clone(self).fetch(client, index));
                    state.loading.insert(index, task.abort_handle());
                }
                None => {
                    state.failed.insert(index, PlaybackError::Transport);
                }
            }
        }
    }

    async fn fetch(self: Arc<Self>, client: &'static reqwest::Client, index: u64) {
        let mut waits = RETRIES.iter();
        let result = loop {
            let (url, renewals) = {
                let address = self.address.lock().await;
                (address.url.clone(), address.renewals)
            };
            match self.request_piece(client, &url, index).await {
                // The same address won't change its mind.
                Err(PlaybackError::ExpiredUrl) if self.renew(renewals).await => {}
                Err(PlaybackError::Transport) => match waits.next() {
                    Some(wait) => tokio::time::sleep(*wait).await,
                    None => break Err(PlaybackError::Transport),
                },
                result => break result,
            }
        };
        let mut state = self.lock();
        state.loading.remove(&index);
        match result {
            Ok((bytes, len)) => {
                state.len = Some(len);
                state.pieces.insert(index, bytes);
            }
            Err(error) => {
                state.failed.insert(index, error);
            }
        }
        self.plan(&mut state);
        self.changed.notify_all();
    }

    /// Replace the address that was refused after `renewals` renewals. The
    /// other requests wait for it. False if there's no new one to be had.
    async fn renew(&self, renewals: usize) -> bool {
        let mut address = self.address.lock().await;
        if address.renewals != renewals {
            return true; // another request already did
        }
        let Some(renew) = &self.renewer else {
            return false;
        };
        if address.renewed.is_some_and(|at| at.elapsed() < FRESH) {
            super::guest_is_limited();
            return false;
        }
        let Some(url) = renew().await else {
            return false;
        };
        *address = Address { url, renewals: renewals + 1, renewed: Some(Instant::now()) };
        true
    }

    /// One piece and the song's length. Errors carry no URL.
    async fn request_piece(
        &self,
        client: &reqwest::Client,
        url: &str,
        index: u64,
    ) -> Result<(Bytes, u64), PlaybackError> {
        let from = index * PIECE;
        let response = client
            .get(url)
            .header("User-Agent", &self.agent)
            .header("Range", format!("bytes={from}-{}", from + PIECE - 1))
            .send()
            .await
            .map_err(|_| PlaybackError::Transport)?;
        classify_stream_status(response.status().as_u16())?;
        // "bytes 0-131071/3433514"
        let len: u64 = response
            .headers()
            .get("content-range")
            .and_then(|v| v.to_str().ok()?.rsplit('/').next()?.parse().ok())
            .ok_or(PlaybackError::Transport)?;
        // A new address must lead to the same file, or its pieces don't fit.
        if self.lock().len.is_some_and(|known| known != len) {
            return Err(PlaybackError::Transport);
        }
        let bytes = response.bytes().await.map_err(|_| PlaybackError::Transport)?;
        let complete = bytes.len() as u64 == PIECE.min(len.saturating_sub(from));
        if complete { Ok((bytes, len)) } else { Err(PlaybackError::Transport) }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Serve `data` with Range support over plain HTTP, `lag` after each
    /// request arrives. Counts requests.
    pub(crate) fn serve_slowly(data: &[u8], lag: Duration) -> (String, Arc<AtomicUsize>) {
        serve_up_to(u64::MAX, data, lag)
    }

    /// The same, but refusing whatever starts at `limit` or later.
    fn serve_up_to(limit: u64, data: &[u8], lag: Duration) -> (String, Arc<AtomicUsize>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/a", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let (counter, data) = (Arc::clone(&hits), Arc::<[u8]>::from(data));
        std::thread::spawn(move || {
            for mut conn in listener.incoming().flatten() {
                counter.fetch_add(1, Ordering::SeqCst);
                let data = Arc::clone(&data);
                std::thread::spawn(move || {
                    let mut request = [0; 2048];
                    let n = conn.read(&mut request).unwrap_or(0);
                    std::thread::sleep(lag);
                    let request = String::from_utf8_lossy(&request[..n]).to_lowercase();
                    let range = request.lines().find_map(|l| l.strip_prefix("range: bytes=")).unwrap();
                    let (from, to) = range.split_once('-').unwrap();
                    let from: usize = from.parse().unwrap();
                    let to = (to.parse::<usize>().unwrap() + 1).min(data.len());
                    let body = data.get(from..to).filter(|b| !b.is_empty());
                    let head = match body {
                        _ if from as u64 >= limit => {
                            let _ = conn.write_all(
                                b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            );
                            return;
                        }
                        Some(body) => format!(
                            "206 Partial Content\r\nContent-Range: bytes {from}-{}/{}\r\nContent-Length: {}",
                            to - 1,
                            data.len(),
                            body.len()
                        ),
                        None => "416 Range Not Satisfiable\r\nContent-Length: 0".into(),
                    };
                    let _ = conn.write_all(format!("HTTP/1.1 {head}\r\nConnection: close\r\n\r\n").as_bytes());
                    let _ = conn.write_all(body.unwrap_or_default());
                });
            }
        });
        (url, hits)
    }

    pub(crate) fn serve(data: &[u8], request: Request) -> (Arc<SongStream>, Arc<AtomicUsize>) {
        let (url, hits) = serve_slowly(data, Duration::ZERO);
        (SongStream::plain(&url, request), hits)
    }

    impl SongStream {
        pub(crate) fn plain(url: &str, request: Request) -> Arc<Self> {
            Self::load(url, "test", &Bytes::new(), None, request)
        }
    }

    const FIRST: Request = Request { id: 1, at_ms: 0 };
    const SECOND: Request = Request { id: 2, at_ms: 0 };

    fn song(pieces: usize) -> Vec<u8> {
        (0..pieces * PIECE as usize + 999).map(|i| (i / 7 % 251) as u8).collect()
    }

    #[test]
    fn a_song_loads_whole_once_and_then_needs_no_network() {
        let data = song(9);
        let (stream, hits) = serve(&data, FIRST);
        let mut out = vec![0; data.len()];
        stream.read(FIRST, 0, &mut out).unwrap();
        assert!(out == data);
        for at in [0, 5 * PIECE + 17, PIECE - 3, 8 * PIECE] {
            let mut probe = [0; 64];
            stream.read(FIRST, at, &mut probe).unwrap();
            assert_eq!(probe, data[at as usize..][..64]);
        }
        assert_eq!(hits.load(Ordering::SeqCst), 10, "each piece was asked for once");
    }

    #[test]
    fn it_loads_ahead_without_being_read() {
        let (stream, _) = serve(&song(9), FIRST);
        let start = Instant::now();
        while !stream.has(9 * PIECE) {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_window_is_bounded_and_keeps_some_of_what_played() {
        assert_eq!(wanted(0, 4), [0, 1, 2, 3]);
        assert_eq!(wanted(3, 4), [3, 2, 1, 0]);
        let wanted = wanted(500, 1000);
        assert_eq!(wanted.len(), WINDOW);
        assert_eq!(wanted[..4], [500, 501, 499, 502]);
        assert!(wanted.contains(&480) && wanted.contains(&550));
    }

    #[test]
    fn a_new_request_interrupts_a_waiting_read() {
        let (url, _) = serve_slowly(&song(1), Duration::from_secs(3));
        let stream = SongStream::plain(&url, FIRST);
        let reader = Arc::clone(&stream);
        let read = std::thread::spawn(move || reader.read(FIRST, 0, &mut [0; 8]));
        std::thread::sleep(Duration::from_millis(50));
        let start = Instant::now();
        stream.ask(SECOND);
        assert_eq!(read.join().unwrap(), Err(Halt::Interrupted));
        assert!(start.elapsed() < Duration::from_millis(100));
        stream.close();
        assert_eq!(stream.read(SECOND, 0, &mut [0; 8]), Err(Halt::Interrupted));
    }

    #[test]
    fn what_failed_ahead_of_time_is_tried_again_when_needed() {
        let data = song(9);
        let (stream, _) = serve(&data, FIRST);
        stream.read(FIRST, 0, &mut [0; 8]).unwrap();
        {
            let mut state = stream.lock();
            state.pieces.remove(&5);
            if let Some(task) = state.loading.remove(&5) {
                task.abort();
            }
            state.failed.insert(5, PlaybackError::Transport);
        }
        let mut out = [0; 8];
        stream.read(FIRST, 5 * PIECE, &mut out).unwrap();
        assert_eq!(out, data[5 * PIECE as usize..][..8]);
    }

    #[test]
    fn a_read_past_the_end_fails() {
        let data = song(1);
        let (stream, _) = serve(&data, FIRST);
        let past = Err(Halt::Failed(PlaybackError::Transport));
        stream.read(FIRST, 0, &mut [0; 8]).unwrap();
        assert_eq!(stream.read(FIRST, data.len() as u64 - 4, &mut [0; 8]), past);
        assert_eq!(stream.read(FIRST, 40 * PIECE, &mut [0; 8]), past);
    }

    /// A renewer that hands out `urls` in turn, and how often it was asked.
    fn renewer(urls: Vec<String>) -> (Option<Renewer>, Arc<AtomicUsize>) {
        let asked = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&asked);
        let renew = move || {
            let url = urls.get(counter.fetch_add(1, Ordering::SeqCst)).cloned();
            Box::pin(async move { url }) as NewUrl
        };
        (Some(Box::new(renew)), asked)
    }

    #[test]
    fn an_expired_address_is_replaced_unnoticed() {
        let data = song(9);
        let old = serve_up_to(3 * PIECE, &data, Duration::ZERO).0;
        let (new, hits) = serve_slowly(&data, Duration::ZERO);
        let (renew, asked) = renewer(vec![new]);
        let stream = SongStream::load(&old, "test", &Bytes::new(), renew, FIRST);
        let mut out = vec![0; data.len()];
        stream.read(FIRST, 0, &mut out).unwrap();
        assert!(out == data);
        assert_eq!(asked.load(Ordering::SeqCst), 1, "one for all waiting requests");
        assert!(hits.load(Ordering::SeqCst) <= 7, "what was loaded is kept");
    }

    #[test]
    fn a_new_address_that_is_refused_too_is_the_last() {
        let data = song(9);
        let short = serve_up_to(3 * PIECE, &data, Duration::ZERO).0;
        let (renew, asked) = renewer(vec![short.clone(); 50]);
        let stream = SongStream::load(&short, "test", &Bytes::new(), renew, FIRST);
        let refused = Err(Halt::Failed(PlaybackError::ExpiredUrl));
        for _ in 0..3 {
            assert_eq!(stream.read(FIRST, 5 * PIECE, &mut [0; 8]), refused);
        }
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        stream.read(FIRST, 0, &mut [0; 8]).unwrap();
    }
}
