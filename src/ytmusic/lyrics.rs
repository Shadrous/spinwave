//! Lyrics for the current song: timed ones from LRCLIB (<https://lrclib.net>),
//! a free, open lyrics database, or else YouTube Music's plain text.
//!
//! LRCLIB is told the song's title, artist and length, and only once its
//! lyrics are opened. One background fetch per song; only the latest result is
//! kept, in memory.
//!
//! YouTube has timed lines too, but only for its Android client, which rejects
//! the web session (HTTP 400) and strips the timings for guests (checked
//! 2026-10-25).

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// How LRCLIB asks apps to identify themselves.
const USER_AGENT: &str = concat!(
    "Spinwave v",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/Shadrous/spinwave)"
);
const LRCLIB: &str = "https://lrclib.net/api";
/// A recording this much longer or shorter (seconds) is another version, whose
/// timings don't fit. LRCLIB's own matching uses the same limit.
const SAME_LENGTH: f64 = 2.0;

/// (video id, result JSON; `None` while the worker runs).
type Slot = Option<(String, Option<String>)>;

fn slot() -> &'static Mutex<Slot> {
    static SLOT: OnceLock<Mutex<Slot>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// The song to find lyrics for.
#[derive(Clone, Debug, Default)]
pub struct Song {
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub duration_secs: u32,
}

/// Lyrics and where they're from. No lines: there are none.
#[derive(Debug, Default, PartialEq, Eq)]
struct Lyrics {
    lines: Vec<String>,
    /// When each line starts, in milliseconds. Empty when nobody knows.
    times: Vec<u32>,
    source: String,
}

/// The song's lyrics JSON (`{"lines": [text], "times": [ms], "source"}`; no
/// `lines` = none, no `times` = not timed), or `""` while loading. The first
/// call for a song starts the fetch; callers poll.
pub fn lyrics_json(song: &Song, gate_status: &str) -> String {
    if song.video_id.is_empty() {
        return String::new();
    }
    let Ok(mut guard) = slot().lock() else {
        return String::new();
    };
    if let Some((id, result)) = guard.as_ref() {
        if *id == song.video_id {
            return result.clone().unwrap_or_default();
        }
    }
    *guard = Some((song.video_id.clone(), None));
    drop(guard);
    let (song, gate) = (song.clone(), gate_status.to_string());
    let _ = std::thread::Builder::new().name("lyrics".to_string()).spawn(move || {
        // Any failure reads as "no lyrics" (never an error dialog).
        let found = fetch(&song, &gate).unwrap_or_default();
        let result = json!({
            "lines": found.lines,
            "times": found.times,
            "source": found.source,
        })
        .to_string();
        if let Ok(mut guard) = slot().lock() {
            if let Some((current, pending)) = guard.as_mut() {
                if *current == song.video_id {
                    *pending = Some(result);
                }
            }
        }
    });
    String::new()
}

/// The best lyrics there are: timed, then YouTube's, then LRCLIB's plain ones.
fn fetch(song: &Song, gate_status: &str) -> Option<Lyrics> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    let open = rt.block_on(from_lrclib(song));
    if open.as_ref().is_some_and(|found| !found.times.is_empty()) {
        return open;
    }
    rt.block_on(from_youtube(&song.video_id, gate_status)).or(open)
}

async fn from_youtube(video_id: &str, gate_status: &str) -> Option<Lyrics> {
    let (mut yt, _gate) = super::live_client(gate_status).ok()?;
    let watch = yt.get_watch_playlist(Some(video_id), None, 10, false, false).await.ok()?;
    let browse_id = watch.get("lyrics")?.as_str()?.to_string();
    let found = yt.get_lyrics(&browse_id, false).await.ok()??;
    let text = |key| found.get(key).and_then(Value::as_str).unwrap_or_default();
    plain(text("lyrics"), text("source"))
}

async fn from_lrclib(song: &Song) -> Option<Lyrics> {
    if song.title.is_empty() || song.artist.is_empty() {
        return None;
    }
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(10))
        .build()
        .ok()?;
    let title = plain_title(&song.title);
    let artist = first_artist(&song.artist);
    let length = song.duration_secs.to_string();
    let mut exact = vec![("track_name", song.title.as_str()), ("artist_name", &song.artist)];
    if (1..=3600).contains(&song.duration_secs) {
        exact.push(("duration", &length));
    }
    let exact = ask(&client, "get", &exact).await.and_then(|found| pick(&[found], song));
    if exact.as_ref().is_some_and(|found| !found.times.is_empty()) {
        return exact;
    }
    // Titles and artists are often written differently there.
    let query = [("track_name", title), ("artist_name", artist)];
    let found = ask(&client, "search", &query).await;
    let found = found.as_ref().and_then(Value::as_array);
    found.and_then(|found| pick(found, song)).or(exact)
}

/// One request to LRCLIB; `None` for anything but an answer.
async fn ask(client: &reqwest::Client, what: &str, query: &[(&str, &str)]) -> Option<Value> {
    /// Set when it asks for fewer requests.
    static QUIET_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);
    if QUIET_UNTIL.lock().ok()?.is_some_and(|until| Instant::now() < until) {
        return None;
    }
    let response = client.get(format!("{LRCLIB}/{what}")).query(query).send().await.ok()?;
    if let Some(wait) = response.headers().get("retry-after") {
        let secs = wait.to_str().ok().and_then(|s| s.parse().ok()).unwrap_or(60u64);
        // A bit longer, so that clients don't all come back at once.
        let wait = Duration::from_secs(secs.min(3600)).mul_f32(1.2);
        *QUIET_UNTIL.lock().ok()? = Some(Instant::now() + wait);
    }
    if !response.status().is_success() {
        return None;
    }
    response.json().await.ok()
}

/// Of LRCLIB's records, the one that fits the song: timed ones first, then the
/// closest in length.
fn pick(records: &[Value], song: &Song) -> Option<Lyrics> {
    let text = |record: &Value, key: &str| {
        record.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
    };
    let same = |a: &str, b: &str| {
        let (a, b) = (letters(a), letters(b));
        !a.is_empty() && !b.is_empty() && (a.contains(&b) || b.contains(&a))
    };
    let fits = records.iter().filter_map(|record| {
        let length = record.get("duration").and_then(Value::as_f64)?;
        let off = (length - f64::from(song.duration_secs)).abs();
        let fits = (song.duration_secs == 0 || off <= SAME_LENGTH)
            && same(&text(record, "artistName"), first_artist(&song.artist))
            && same(&text(record, "trackName"), plain_title(&song.title));
        fits.then_some((off, record))
    });
    let source = "Lyrics from LRCLIB";
    let mut fits: Vec<_> = fits.collect();
    fits.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Without the song's length, the timings may be another version's.
    let timed = fits.iter().filter(|_| song.duration_secs > 0);
    timed
        .filter_map(|(_, record)| timed_lines(&text(record, "syncedLyrics"), source))
        .next()
        .or_else(|| fits.iter().find_map(|(_, record)| plain(&text(record, "plainLyrics"), source)))
}

fn plain(text: &str, source: &str) -> Option<Lyrics> {
    let lines: Vec<String> = text.trim().lines().map(|l| l.trim().to_string()).collect();
    (!lines.is_empty()).then(|| Lyrics { lines, times: Vec::new(), source: source.to_string() })
}

/// Parse LRC: `[01:23.45] words`, possibly with several times in front.
fn timed_lines(lrc: &str, source: &str) -> Option<Lyrics> {
    let mut lines: Vec<(u32, &str)> = Vec::new();
    for line in lrc.lines() {
        let mut rest = line.trim();
        let mut times = Vec::new();
        while let Some((tag, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some(time) = lrc_time(tag) else { break };
            times.push(time);
            rest = after.trim_start();
        }
        lines.extend(times.into_iter().map(|time| (time, rest)));
    }
    lines.sort_by_key(|(time, _)| *time);
    if lines.iter().all(|(_, words)| words.is_empty()) {
        return None;
    }
    Some(Lyrics {
        times: lines.iter().map(|(time, _)| *time).collect(),
        lines: lines.into_iter().map(|(_, words)| words.to_string()).collect(),
        source: source.to_string(),
    })
}

/// `mm:ss`, `mm:ss.xx` or `mm:ss.xxx` in milliseconds.
fn lrc_time(tag: &str) -> Option<u32> {
    let (minutes, seconds) = tag.split_once(':')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let whole = seconds.split('.').next()?;
    if !digits(minutes) || !digits(whole) {
        return None;
    }
    let seconds: f64 = seconds.parse().ok().filter(|s| *s < 60.0)?;
    let minutes: u32 = minutes.parse().ok().filter(|m| *m < 1000)?;
    Some(minutes * 60_000 + (seconds * 1000.0).round() as u32)
}

/// A title without its "(Official Video)", "[Remastered]" or "feat." part.
fn plain_title(title: &str) -> &str {
    let lower = title.to_ascii_lowercase();
    let end = [" (", " [", " feat. ", " ft. ", " | "]
        .iter()
        .filter_map(|mark| lower.find(mark))
        .filter(|at| *at > 0)
        .min();
    title[..end.unwrap_or(title.len())].trim()
}

/// The first of "One, Two & Three".
fn first_artist(artists: &str) -> &str {
    let end = [", ", " & ", " • ", " feat. ", " x "]
        .iter()
        .filter_map(|mark| artists.find(mark))
        .filter(|at| *at > 0)
        .min();
    artists[..end.unwrap_or(artists.len())].trim()
}

/// Only what's compared: letters and digits, in lower case and without
/// accents, which are often left out ("Şımarık", "Simarik").
fn letters(s: &str) -> String {
    let plain = |c| match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ğ' => 'g',
        'ì' | 'í' | 'î' | 'ï' | 'ı' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
        'ş' | 'š' => 's',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ž' => 'z',
        c => c,
    };
    let lower = s.chars().flat_map(char::to_lowercase);
    lower.filter(|c| c.is_alphanumeric()).map(plain).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(title: &str, artist: &str, duration_secs: u32) -> Song {
        Song {
            video_id: "v".into(),
            title: title.into(),
            artist: artist.into(),
            duration_secs,
        }
    }

    fn record(title: &str, artist: &str, duration: f64, synced: Option<&str>) -> Value {
        json!({
            "trackName": title, "artistName": artist, "duration": duration,
            "plainLyrics": "plain", "syncedLyrics": synced,
        })
    }

    #[test]
    fn lrc_lines_get_their_times_in_order() {
        let lrc = "[ar:Someone]\n[00:12.5] b\n[00:01.25]a\n[01:00.123][00:20.00] again\n[00:30.00]\nno time";
        let found = timed_lines(lrc, "s").unwrap();
        assert_eq!(found.times, [1250, 12_500, 20_000, 30_000, 60_123]);
        assert_eq!(found.lines, ["a", "b", "again", "", "again"]);
    }

    #[test]
    fn odd_lrc_is_no_lyrics() {
        for lrc in ["", "[ti:x]", "[00:10.00]\n[00:20.00] ", "[-1:00] x", "[00:99] x", "[é:1] x", "[1e3:00] x"] {
            assert_eq!(timed_lines(lrc, ""), None, "{lrc:?}");
        }
    }

    #[test]
    fn only_the_same_recording_is_timed() {
        let song = song("Song (Official Video)", "Band & Friend", 200);
        let timed = Some("[00:01.00] x");
        let close = |title, artist, length| {
            pick(&[record(title, artist, length, timed)], &song).is_some_and(|l| !l.times.is_empty())
        };
        assert!(close("SONG", "The Band", 201.5));
        assert!(!close("Song", "Band", 210.0), "another version");
        assert!(!close("Song", "Others", 200.0), "a cover");
        assert!(!close("Else", "Band", 200.0));
        let written = pick(&[record("Simarik", "TARKAN", 191.0, timed)], &self::song("Şımarık", "Tarkan", 191));
        assert!(written.is_some());
        assert_eq!(letters("İĞNE 2"), "igne2");
        let found = pick(
            &[
                record("Song", "Band", 200.0, None),
                record("Song", "Band", 202.0, Some("[00:02.00] far")),
                record("Song", "Band", 199.5, Some("[00:01.00] near")),
            ],
            &song,
        );
        assert_eq!(found.unwrap().lines, ["near"], "timed and closest wins");
    }

    #[test]
    fn plain_lyrics_are_the_last_resort() {
        let found = pick(&[record("Song", "Band", 200.0, None)], &song("Song", "Band", 200)).unwrap();
        assert_eq!((found.lines, found.times), (vec!["plain".to_string()], vec![]));
        assert_eq!(plain("a\n\nb\n", "").unwrap().lines, ["a", "", "b"]);
        assert_eq!(plain(" \n", ""), None);
    }

    #[test]
    fn titles_and_artists_are_simplified() {
        assert_eq!(plain_title("Hello (Live) [HD]"), "Hello");
        assert_eq!(plain_title("(Intro)"), "(Intro)");
        assert_eq!(plain_title("İzmir ft. X"), "İzmir");
        assert_eq!(first_artist("A, B & C"), "A");
        assert_eq!(first_artist("Solo"), "Solo");
    }

    /// `cargo test lrclib_answers -- --ignored --nocapture`
    #[test]
    #[ignore = "needs the network"]
    fn lrclib_answers() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        for song in [
            song("Never Gonna Give You Up", "Rick Astley", 214),
            song("Bohemian Rhapsody (Remastered 2011)", "Queen", 354),
            song("Gangnam Style (강남스타일)", "PSY", 252),
            song("Şımarık", "Tarkan", 191),
            song("No Such Song Qzx", "Nobody Qzx", 100),
        ] {
            let found = rt.block_on(from_lrclib(&song));
            let count = found.as_ref().map(|f| (f.lines.len(), f.times.len()));
            eprintln!("{}: {count:?}", song.title);
        }
    }
}
