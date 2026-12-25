//! `--snapshot out.png`: draw one frame offscreen from the lists cached on
//! disk, for checking a screen when no display is free. No window, no audio,
//! and no keychain access (so no prompt).
//!
//! `--show <home|library|history|playlist|artist|album|settings>` picks the
//! screen; `--with <playing|queue|menu|lyrics|toast|sign-in|cookie|upgrade>`
//! (repeatable) adds to it; `--theme "<seed> <light|dark>"` and
//! `--size 1200x740` do what they say. A playlist or page is filled with the
//! cached home feed.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use rugkit::{Harness, OffscreenRenderer, Size, Ui};

use crate::controller::Controller;
use crate::state::{CardKind, PageInfo, Screen, SignIn, Source};
use crate::views::{self, Ctx};
use crate::{art, colors};

/// The longest to wait for thumbnails, and how long without a new one means
/// they're all in.
const ART_WAIT: Duration = Duration::from_secs(6);
const ART_QUIET: Duration = Duration::from_millis(1200);

pub fn run(args: &[String]) -> Result<(), String> {
    let values = |flag: &str| {
        let pairs = args.windows(2).filter(|pair| pair[0] == flag);
        pairs.map(|pair| pair[1].clone()).collect::<Vec<_>>()
    };
    let one = |flag: &str| values(flag).into_iter().next();
    let out = one("--snapshot").unwrap_or_else(|| "spinwave.png".into());
    let theme = one("--theme").unwrap_or_else(|| "ocean dark".into());
    let (seed, appearance) = theme
        .split_once(' ')
        .ok_or("--theme \"<seed> <light|dark>\"")?;
    let size = one("--size").unwrap_or_else(|| "1200x740".into());
    let side = |text: &str| text.parse::<f64>().map_err(|e| format!("--size: {e}"));
    let (w, h) = size.split_once('x').ok_or("--size <width>x<height>")?;
    let size = Size::new(side(w)?, side(h)?);

    colors::apply(seed, appearance == "dark");
    let cx = Ctx::new(Rc::new(RefCell::new(Controller::new())));
    cx.s.seed.set(seed.into());
    cx.s.appearance.set(appearance.into());
    cx.s.window.set(size);
    cx.app.borrow_mut().show_offline();
    let view = cx.clone();
    let mut window = Harness::from_ui(Ui::new(move || views::window(&view)), size);
    show(&cx, &one("--show").unwrap_or_default())?;
    for extra in values("--with") {
        add(&cx, &extra)?;
    }

    let started = Instant::now();
    let mut canvas = rugkit::Canvas::new();
    let mut last_art = (art::version(), started);
    while started.elapsed() < ART_WAIT && last_art.1.elapsed() < ART_QUIET {
        cx.app.borrow_mut().pump();
        if art::version() != last_art.0 {
            last_art = (art::version(), Instant::now());
            cx.s.art_version.set((last_art.0, 0));
        }
        cx.lyrics.lay_out(&mut canvas.begin_frame(1.0), &cx.s);
        cx.lyrics.update(&cx.s);
        window.step(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(50));
    }
    window.settle();
    let mut renderer = OffscreenRenderer::new()?;
    let (w, h, rgba) = window.render_offscreen(&mut renderer, colors::colors().surface)?;
    let picture = image::RgbaImage::from_raw(w, h, rgba).ok_or("bad frame")?;
    picture.save(&out).map_err(|e| e.to_string())
}

fn show(cx: &Ctx, screen: &str) -> Result<(), String> {
    let s = cx.s;
    let page = |kind: CardKind, title: &str| {
        let mut rows = s.songs.get_untracked().to_vec();
        if kind == CardKind::Artist {
            rows.truncate(5);
        }
        s.page.set(Some(Rc::new(PageInfo {
            kind,
            id: "preview".into(),
            title: title.into(),
            subtitle: "A line about it".into(),
            art: rows
                .first()
                .map(|t| t.thumbnail_url.clone())
                .unwrap_or_default(),
            artist: if kind == CardKind::Album {
                "Artist"
            } else {
                ""
            }
            .into(),
            artist_id: "preview".into(),
            shelves: vec![("Albums".into(), s.cards.get_untracked().to_vec())],
        })));
        s.page_songs.set(Rc::new(rows));
        Screen::Page
    };
    s.screen.set(match screen {
        "" | "home" => Screen::Home,
        "library" => Screen::Library,
        "history" => Screen::History,
        "settings" => Screen::Settings,
        "playlist" => {
            s.playlist_title.set("A playlist".into());
            s.playlist_status.set("Preview rows".into());
            s.playlist_songs.set(s.songs.get_untracked());
            Screen::Playlist
        }
        "artist" => page(CardKind::Artist, "An artist"),
        "album" => page(CardKind::Album, "An album"),
        other => return Err(format!("unknown screen {other:?}")),
    });
    Ok(())
}

fn add(cx: &Ctx, extra: &str) -> Result<(), String> {
    let s = cx.s;
    let mut app = cx.app.borrow_mut();
    match extra {
        "playing" => app.preview_playing(),
        "queue" => app.toggle_queue(),
        "menu" => app.open_menu(Source::Songs, 1, 900.0, 420.0),
        "lyrics" => {
            app.toggle_lyrics();
            s.lyrics_note.set(String::new());
            s.lyrics.set(std::rc::Rc::new(crate::state::Lyrics {
                lines: (1..=40)
                    .map(|i| "A placeholder line of words, again ".repeat(1 + i % 2))
                    .collect(),
                times: (0..40u32).map(|i| i.saturating_sub(12) * 4000).collect(),
                source: "A placeholder source".into(),
            }));
        }
        "toast" => app.toast("Song link copied"),
        "sign-in" => {
            s.sign_in_open.set(true);
            s.sign_in.set(SignIn::Waiting);
        }
        "cookie" => s.cookie_open.set(true),
        "upgrade" => s.upgrade_open.set(true),
        other => return Err(format!("unknown extra {other:?}")),
    }
    Ok(())
}
