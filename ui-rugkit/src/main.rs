//! Spinwave on rugkit: a prototype of the main screen.
//!
//! It shares the Qt app's non-UI code as-is (session and keyring, the
//! fail-closed Premium gate, YouTube Music home and search, the shuffle queue
//! and the rodio player) by including those source files from `../src`, and
//! replaces Qt Quick with rugkit. What works: restoring the session saved by
//! the Spinwave app, the live home feed, search, playing a row (the list
//! becomes the queue), play/pause, next/previous, shuffle, repeat, radio,
//! seeking on the progress bar, and cover art. Sign-in, the library, history,
//! settings, lyrics, likes and media keys are still Qt-only.
//!
//! Prints `first-frame-ms N` to stderr on the first presented frame.

// Shared with the Qt shell. Each file is compiled here unchanged; items only
// the Qt shell uses are dead code in this build.
#[allow(dead_code, unused_imports)]
#[rustfmt::skip] // shared files keep the Qt app's formatting
#[path = "../../src/auth/mod.rs"]
mod auth;
#[allow(dead_code, unused_imports)]
#[rustfmt::skip] // shared files keep the Qt app's formatting
#[path = "../../src/disk_cache.rs"]
mod disk_cache;
#[allow(dead_code, unused_imports)]
#[rustfmt::skip] // shared files keep the Qt app's formatting
#[path = "../../src/legal.rs"]
mod legal;
#[allow(dead_code, unused_imports)]
#[rustfmt::skip] // shared files keep the Qt app's formatting
#[path = "../../src/models/data.rs"]
mod models;
#[allow(dead_code, unused_imports)]
#[rustfmt::skip] // shared files keep the Qt app's formatting
#[path = "../../src/paths.rs"]
mod paths;
#[allow(dead_code, unused_imports)]
#[rustfmt::skip] // shared files keep the Qt app's formatting
#[path = "../../src/playback/mod.rs"]
mod playback;
#[allow(dead_code, unused_imports)]
#[rustfmt::skip] // shared files keep the Qt app's formatting
#[path = "../../src/premium_gate.rs"]
mod premium_gate;
#[allow(dead_code, unused_imports)]
#[rustfmt::skip] // shared files keep the Qt app's formatting
#[path = "../../src/ytmusic/mod.rs"]
mod ytmusic;

mod art;
#[cfg(feature = "diag")]
mod diag;
mod player;
mod selftest;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use rugkit::images::{load_image, ImageRequest, ImageState};
use rugkit::prelude::*;
use rugkit::{
    register_font_file, text_input, A11yAction, A11yTree, App, Button, ImeState, InputEvent,
    IntoProp, Stack, Text, Ui, WakeHandle,
};

use playback::PlaybackState;
use player::{Player, Signals};

const ROW_HEIGHT: f64 = 72.0;
const COVER_WIDTH: f64 = 360.0;

// Palette: the Qt app's dark Material 3 scheme.
const SURFACE: Color = Color::rgb8(0x11, 0x13, 0x18);
const CONTAINER: Color = Color::rgb8(0x1d, 0x20, 0x24);
const CONTAINER_HIGH: Color = Color::rgb8(0x28, 0x2a, 0x2f);
const PRIMARY: Color = Color::rgb8(0xaa, 0xc7, 0xff);
const ON_PRIMARY: Color = Color::rgb8(0x0a, 0x30, 0x5f);
const SECONDARY_CONTAINER: Color = Color::rgb8(0x3e, 0x47, 0x59);
const ON_SURFACE: Color = Color::rgb8(0xe2, 0xe2, 0xe9);
const ON_SURFACE_VARIANT: Color = Color::rgb8(0xc4, 0xc6, 0xd0);
const BRAND: Color = Color::rgb8(0x2f, 0x6b, 0xf0);
const PLACEHOLDER: Color = Color::rgb8(0x33, 0x36, 0x3d);
const ERROR: Color = Color::rgb8(0xff, 0xb4, 0xab);

const TEXT_FONT: &str = "Roboto";
const TITLE_FONT: &str = "Google Sans Flex";
const ICON_FONT: &str = "Material Symbols Rounded";

type Shared = Rc<RefCell<Player>>;

// ---- Fonts --------------------------------------------------------------------------------

/// The fonts the Qt app bundles: next to the executable in an app bundle,
/// then `$SPINWAVE_FONTS`, then the installed app.
fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(macos) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(PathBuf::from))
    {
        dirs.push(macos.join("../Resources/fonts"));
    }
    if let Some(dir) = std::env::var_os("SPINWAVE_FONTS") {
        dirs.push(PathBuf::from(dir));
    }
    dirs.push(PathBuf::from(
        "/Applications/Spinwave.app/Contents/Resources/fonts",
    ));
    dirs
}

fn load_fonts() {
    for file in [
        "Roboto.ttf",
        "GoogleSansFlex.ttf",
        "MaterialSymbolsRounded.ttf",
    ] {
        let found = font_dirs()
            .into_iter()
            .map(|d| d.join(file))
            .find(|p| p.is_file());
        match found {
            Some(path) => {
                if let Err(err) = register_font_file(&path) {
                    eprintln!("spinwave-rugkit: {}: {err}", path.display());
                }
            }
            None => eprintln!("spinwave-rugkit: {file} not found; using the system face"),
        }
    }
}

fn font(name: &str) -> FontFamily {
    FontFamily::Named(name.into())
}

// ---- Small views ------------------------------------------------------------------------

fn label(content: impl IntoProp<String>, size: f32, weight: FontWeight, color: Color) -> Text {
    text(content)
        .size(size)
        .weight(weight)
        .family(font(TEXT_FONT))
        .color(color)
}

/// An icon from Material Symbols, by ligature name.
fn glyph(name: impl IntoProp<String>, size: f32, color: impl IntoProp<Color>) -> Text {
    text(name).size(size).family(font(ICON_FONT)).color(color)
}

const fn insets(top: f64, right: f64, bottom: f64, left: f64) -> Insets {
    Insets {
        top,
        right,
        bottom,
        left,
    }
}

fn spacer() -> Stack {
    column(()).grow(1.0)
}

fn time_label(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// Run `f` on the player from a UI callback.
fn act(p: &Shared, f: impl Fn(&mut Player) + 'static) -> impl Fn() + 'static {
    let p = p.clone();
    move || f(&mut p.borrow_mut())
}

// ---- Rail ---------------------------------------------------------------------------------

fn rail_item(name: &'static str, title: &'static str, active: bool) -> Stack {
    let pill = row((glyph(name, 24.0, ON_SURFACE),))
        .justify(Justify::Center)
        .width(56.0)
        .height(32.0)
        .radius(16.0)
        .background(if active {
            SECONDARY_CONTAINER
        } else {
            Color::TRANSPARENT
        });
    let weight = if active {
        FontWeight::BOLD
    } else {
        FontWeight::MEDIUM
    };
    // Only Home exists in this prototype; the rest are shown for layout.
    column((pill, label(title, 12.0, weight, ON_SURFACE)))
        .gap(4.0)
        .opacity(if active { 1.0 } else { 0.38 })
}

fn rail(s: Signals) -> Stack {
    column((
        row((glyph("graphic_eq", 28.0, Color::WHITE),))
            .justify(Justify::Center)
            .width(56.0)
            .height(56.0)
            .radius(16.0)
            .background(BRAND),
        rail_item("home", "Home", true),
        rail_item("library_music", "Library", false),
        rail_item("history", "History", false),
        rail_item("settings", "Settings", false),
        spacer(),
        label(
            move || s.account.get(),
            11.0,
            FontWeight::MEDIUM,
            ON_SURFACE_VARIANT,
        )
        .elide()
        .width(80.0),
    ))
    .gap(20.0)
    .padding(insets(8.0, 0.0, 0.0, 0.0))
    .width(80.0)
}

// ---- Cover pane ---------------------------------------------------------------------------

/// The now-playing cover. Shown only once a song has been started.
fn cover_pane(s: Signals) -> Stack {
    let art = canvas(move |p, rect| {
        let _ = s.art_version.get();
        let url = s.cover_url.get();
        let hires = models::hires_thumbnail_url(&url);
        let scale = p.scale();
        let ready = art::path_for(&hires).and_then(|path| {
            let request = ImageRequest::file(path)
                .size(
                    (rect.width() * scale).ceil() as u32,
                    (rect.height() * scale).ceil() as u32,
                )
                .fit(ImageFit::Cover);
            load_image(&request).ready().cloned()
        });
        match ready {
            Some(img) => p.draw_image_fit(rect, 0.0, &img, ImageFit::Cover),
            None => p.fill_rect(rect, 0.0, CONTAINER),
        }
    });
    let chip = row((label(
        move || {
            let (pos, len) = s.queue_pos.get();
            if len > 0 {
                format!("Track {pos} of {len}")
            } else {
                String::new()
            }
        },
        13.0,
        FontWeight::MEDIUM,
        SURFACE,
    ),))
    .height(32.0)
    .padding(Insets::symmetric(0.0, 12.0))
    .radius(16.0)
    .background(ON_SURFACE)
    .visible(move || s.queue_pos.get().1 > 0);
    zstack((
        // A canvas keeps a fixed size (unlike `image`, stacks don't stretch it),
        // so size it to the pane: the window height less the screen padding.
        art.width(COVER_WIDTH)
            .height(move || (s.window_height.get() - 24.0).max(0.0)),
        column((chip,))
            .align(Align::Start)
            .justify(Justify::Start)
            .padding(12.0),
    ))
    .radius(28.0)
    .background(CONTAINER)
    .clip()
    .visible(move || !s.video_id.get().is_empty())
}

// ---- Header -------------------------------------------------------------------------------

fn search_pill(p: &Shared) -> Stack {
    let query = signal(String::new());
    let player = p.clone();
    row((
        glyph("search", 24.0, ON_SURFACE),
        text_input(query)
            .placeholder("Search songs, artists, albums")
            .size(16.0)
            .on_submit(move |q| player.borrow_mut().search(&q))
            .background(Color::TRANSPARENT)
            .grow(1.0),
    ))
    .gap(4.0)
    .padding(insets(0.0, 12.0, 0.0, 16.0))
    .height(56.0)
    .radius(28.0)
    .background(CONTAINER_HIGH)
    .fill_width()
}

fn pill(
    name: impl IntoProp<String>,
    title: impl IntoProp<String>,
    bg: Option<Color>,
    fg: Color,
) -> Button {
    let b = button(title)
        .flat()
        .leading(glyph(name, 24.0, fg))
        .label_family(font(TEXT_FONT))
        .label_size(18.0)
        .label_weight(FontWeight::SEMIBOLD)
        .label_color(fg)
        .height(56.0)
        .padding(Insets::symmetric(0.0, 28.0));
    match bg {
        Some(bg) => b.tint(bg),
        None => b.border(1.0, ON_SURFACE_VARIANT),
    }
}

fn header(p: &Shared, s: Signals) -> Stack {
    let playing_now = move || !s.video_id.get().is_empty();
    column((
        row((
            row((label(
                move || {
                    if playing_now() {
                        "Now playing".to_string()
                    } else {
                        "Browse".to_string()
                    }
                },
                15.0,
                FontWeight::REGULAR,
                PRIMARY,
            ),))
            .height(32.0)
            .padding(Insets::symmetric(0.0, 12.0))
            .radius(8.0)
            .background(SECONDARY_CONTAINER),
            label(
                move || format!("{} • {}", s.list_title.get(), s.list_status.get()),
                15.0,
                FontWeight::REGULAR,
                ON_SURFACE,
            )
            .elide(),
        ))
        .gap(12.0),
        label(
            move || {
                if playing_now() {
                    s.title.get()
                } else {
                    s.list_title.get()
                }
            },
            64.0,
            FontWeight::BOLD,
            ON_SURFACE,
        )
        .family(font(TITLE_FONT))
        .elide()
        .fill_width(),
        label(
            move || {
                let err = s.error.get();
                if !err.is_empty() {
                    return err;
                }
                let next = s.next_title.get();
                match (s.artist.get(), next.is_empty()) {
                    (a, true) => a,
                    (a, false) => format!("{a}    Up next: {next}"),
                }
            },
            16.0,
            FontWeight::REGULAR,
            ON_SURFACE_VARIANT,
        )
        .color(move || {
            if s.error.get().is_empty() {
                ON_SURFACE_VARIANT
            } else {
                ERROR
            }
        })
        .elide()
        .fill_width(),
        row((
            pill(
                move || {
                    if s.playing.get() {
                        "pause"
                    } else {
                        "play_arrow"
                    }
                    .to_string()
                },
                move || if s.playing.get() { "Pause" } else { "Play" }.to_string(),
                Some(PRIMARY),
                ON_PRIMARY,
            )
            .on_click(act(p, Player::play_or_start)),
            pill("shuffle", "Shuffle", Some(SECONDARY_CONTAINER), ON_SURFACE)
                .on_click(act(p, Player::shuffle_play)),
            pill(
                "sensors",
                move || {
                    if s.radio.get() {
                        "Radio on"
                    } else {
                        "Start radio"
                    }
                    .to_string()
                },
                None,
                ON_SURFACE,
            )
            .on_click(act(p, Player::toggle_radio)),
        ))
        .gap(12.0),
    ))
    .gap(12.0)
    .align(Align::Start)
    .padding(insets(8.0, 0.0, 0.0, 0.0))
    .fill_width()
}

// ---- Song list ----------------------------------------------------------------------------

fn song_list(p: &Shared, s: Signals) -> Stack {
    let title_style = TextStyle::new(16.0)
        .family(font(TEXT_FONT))
        .color(ON_SURFACE);
    let playing_style = TextStyle::new(16.0).family(font(TEXT_FONT)).color(PRIMARY);
    let artist_style = TextStyle::new(14.0)
        .family(font(TEXT_FONT))
        .color(ON_SURFACE_VARIANT);
    let lines = std::cell::Cell::new(None::<(f64, f64)>);
    let player = p.clone();

    let list = virtual_list(
        move || s.songs.get().len(),
        ROW_HEIGHT,
        move |p, i, rect| {
            let songs = s.songs.get_untracked();
            let Some(song) = songs.get(i) else { return };
            let (title_h, artist_h) = *lines.get().get_or_insert_with(|| {
                let l = (
                    p.measure_text("Ag", None, &title_style).height,
                    p.measure_text("Ag", None, &artist_style).height,
                );
                lines.set(Some(l));
                l
            });
            let art = Rect::from_xywh(rect.x0 + 28.0, rect.y0 + 8.0, 56.0, 56.0);
            let px = (56.0 * p.scale()).ceil() as u32;
            let thumb =
                art::path_for(&models::small_thumbnail_url(&song.thumbnail_url)).map(|path| {
                    load_image(&ImageRequest::file(path).size(px, px).fit(ImageFit::Cover))
                });
            match thumb {
                Some(ImageState::Ready(img)) => p.draw_image_fit(art, 14.0, &img, ImageFit::Cover),
                _ => p.fill_rect(art, 14.0, PLACEHOLDER),
            }

            let is_current = s.video_id.get_untracked() == song.video_id;
            let duration_w = p.measure_text(&song.duration, None, &artist_style).width;
            let right = rect.x1 - 28.0;
            let text_x = art.x1 + 16.0;
            let text_w = (right - duration_w - 16.0 - text_x).max(0.0);
            let top = rect.y0 + (ROW_HEIGHT - title_h - artist_h) / 2.0;
            let style = if is_current {
                &playing_style
            } else {
                &title_style
            };
            p.text_elided(&song.title, Point::new(text_x, top), text_w, style);
            p.text_elided(
                &song.artist,
                Point::new(text_x, top + title_h),
                text_w,
                &artist_style,
            );
            p.text(
                &song.duration,
                Point::new(right - duration_w, rect.y0 + (ROW_HEIGHT - artist_h) / 2.0),
                &artist_style,
            );
        },
    )
    .on_row_click(move |i| player.borrow_mut().play_row(i))
    .hover_background(CONTAINER_HIGH)
    .fill_width()
    .height(0.0)
    .grow(1.0);

    column((
        row((label(
            move || s.list_title.get(),
            22.0,
            FontWeight::SEMIBOLD,
            ON_SURFACE,
        )
        .elide(),))
        .padding(insets(0.0, 28.0, 0.0, 28.0))
        .fill_width(),
        list,
    ))
    .align(Align::Stretch)
    .padding(insets(16.0, 0.0, 0.0, 0.0))
    .radius(28.0)
    .background(CONTAINER)
    .clip()
    .fill_width()
    .grow(1.0)
}

// ---- Player bar ---------------------------------------------------------------------------

fn round_button(
    name: impl IntoProp<String>,
    a11y: &'static str,
    size: f64,
    bg: Option<Color>,
    fg: impl IntoProp<Color>,
) -> Button {
    let b = button("")
        .flat()
        .leading(glyph(name, (size / 2.0) as f32, fg))
        .width(size)
        .height(size)
        .a11y_label(a11y);
    match bg {
        Some(bg) => b.tint(bg),
        None => b,
    }
}

fn player_bar(p: &Shared, s: Signals) -> Stack {
    let thumb = canvas(move |p, rect| {
        let _ = s.art_version.get();
        let url = models::small_thumbnail_url(&s.cover_url.get());
        let px = (rect.width() * p.scale()).ceil() as u32;
        let ready = art::path_for(&url).and_then(|path| {
            load_image(&ImageRequest::file(path).size(px, px).fit(ImageFit::Cover))
                .ready()
                .cloned()
        });
        match ready {
            Some(img) => p.draw_image_fit(rect, 16.0, &img, ImageFit::Cover),
            None => p.fill_rect(rect, 16.0, PLACEHOLDER),
        }
    })
    .width(56.0)
    .height(56.0)
    .visible(move || !s.video_id.get().is_empty());

    let active = |on: bool| if on { PRIMARY } else { ON_SURFACE };
    let controls = row((
        thumb,
        column((
            label(
                move || s.title.get(),
                16.0,
                FontWeight::SEMIBOLD,
                ON_SURFACE,
            )
            .elide()
            .fill_width(),
            label(
                move || s.artist.get(),
                14.0,
                FontWeight::REGULAR,
                ON_SURFACE_VARIANT,
            )
            .elide()
            .fill_width(),
        ))
        .align(Align::Start)
        .width(220.0),
        spacer(),
        round_button(
            "shuffle",
            "Shuffle",
            48.0,
            Some(SECONDARY_CONTAINER),
            move || active(s.shuffle.get()),
        )
        .on_click(act(p, Player::toggle_shuffle)),
        round_button(
            "skip_previous",
            "Previous",
            48.0,
            Some(CONTAINER_HIGH),
            ON_SURFACE,
        )
        .on_click(act(p, Player::prev)),
        round_button(
            move || {
                match (s.state.get(), s.playing.get()) {
                    (PlaybackState::Loading, _) => "hourglass_empty",
                    (_, true) => "pause",
                    _ => "play_arrow",
                }
                .to_string()
            },
            "Play or pause",
            56.0,
            Some(PRIMARY),
            ON_PRIMARY,
        )
        .on_click(act(p, Player::toggle_play)),
        round_button("skip_next", "Next", 48.0, Some(CONTAINER_HIGH), ON_SURFACE)
            .on_click(act(p, Player::next)),
        round_button(
            move || {
                if s.loop_mode.get() == "one" {
                    "repeat_one"
                } else {
                    "repeat"
                }
                .to_string()
            },
            "Repeat",
            48.0,
            None,
            move || active(s.loop_mode.get() != "off"),
        )
        .on_click(act(p, Player::cycle_loop)),
        spacer(),
    ))
    .gap(16.0)
    .fill_width();

    let seek_player = p.clone();
    // The track's painted width, for turning a click into a fraction.
    let track_width = Rc::new(std::cell::Cell::new(0.0f64));
    let painted_width = track_width.clone();
    let track = canvas(move |p, rect| {
        painted_width.set(rect.width());
        let (pos, dur) = (s.position.get(), s.duration.get());
        let progress = if dur > 0 {
            (pos as f64 / dur as f64).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let bar = Rect::from_xywh(
            rect.x0,
            rect.y0 + rect.height() / 2.0 - 2.0,
            rect.width(),
            4.0,
        );
        p.fill_rect(bar, 2.0, SECONDARY_CONTAINER);
        p.fill_rect(
            Rect::from_xywh(bar.x0, bar.y0, bar.width() * progress, 4.0),
            2.0,
            PRIMARY,
        );
    })
    .on_click(move |pt| {
        let width = track_width.get();
        if width > 0.0 {
            seek_player.borrow_mut().seek_fraction(pt.x / width);
        }
    })
    .height(16.0)
    .grow(1.0);
    let time_row = row((
        label(
            move || time_label(s.position.get()),
            13.0,
            FontWeight::REGULAR,
            ON_SURFACE_VARIANT,
        )
        // Equal-width digits: a tick must not change the label's width.
        .tabular_numbers(),
        track,
        label(
            move || {
                format!(
                    "-{}",
                    time_label(s.duration.get().saturating_sub(s.position.get()))
                )
            },
            13.0,
            FontWeight::REGULAR,
            ON_SURFACE_VARIANT,
        )
        .tabular_numbers(),
    ))
    .gap(12.0)
    .fill_width();

    column((controls, time_row))
        .gap(10.0)
        .padding(insets(14.0, 20.0, 12.0, 20.0))
        .height(120.0)
        .radius(28.0)
        .background(CONTAINER)
        .fill_width()
}

// ---- Screen and app -----------------------------------------------------------------------

fn screen(p: Shared) -> Stack {
    set_theme(Theme {
        background: SURFACE,
        surface: CONTAINER,
        ink: ON_SURFACE,
        ink_soft: ON_SURFACE_VARIANT,
        accent: PRIMARY,
        ..theme()
    });
    let s = p.borrow().s;
    row((
        rail(s),
        cover_pane(s),
        column((
            search_pill(&p),
            header(&p, s),
            song_list(&p, s),
            player_bar(&p, s),
        ))
        .gap(12.0)
        .align(Align::Stretch)
        .grow(1.0),
    ))
    .gap(12.0)
    .padding(12.0)
    .align(Align::Stretch)
    .fill_width()
    .grow(1.0)
}

struct Spinwave {
    ui: Ui,
    player: Shared,
    launched: Instant,
    first_frame: bool,
    art_seen: u64,
    selftest: Option<selftest::SelfTest>,
}

impl Spinwave {
    /// Move finished background work (session, lists, playback, art) into
    /// signals and advance the position.
    fn apply_background_work(&mut self) {
        self.player.borrow_mut().pump();
        if let Some(test) = self.selftest.as_mut() {
            test.tick(&mut self.player.borrow_mut());
        }
        let version = art::version();
        if version != self.art_seen {
            self.art_seen = version;
            self.player.borrow().s.art_version.set(version);
        }
    }
}

impl App for Spinwave {
    fn attach(&mut self, wake: WakeHandle) {
        art::set_wake(wake.clone());
        self.player.borrow_mut().attach(wake.clone());
        self.ui.attach(wake);
    }

    /// A wake (worker result, art download, position tick): apply it, and
    /// draw only if that changed something on screen.
    fn woken(&mut self) -> bool {
        self.apply_background_work();
        self.ui.woken()
    }

    fn draw(&mut self, painter: &mut Painter<'_>, frame: &FrameInfo) {
        // Frames also come from input and animation; cheap when nothing is new.
        self.apply_background_work();
        let height = self.player.borrow().s.window_height;
        if (height.get_untracked() - frame.size.height).abs() > 0.5 {
            height.set(frame.size.height);
        }
        self.ui.draw(painter, frame);
    }

    fn frame_presented(&mut self, _frame: &FrameInfo) {
        if !self.first_frame {
            self.first_frame = true;
            eprintln!("first-frame-ms {}", self.launched.elapsed().as_millis());
        }
    }

    fn event(&mut self, event: &InputEvent) {
        self.ui.event(event);
    }

    fn wants_frame(&self) -> bool {
        self.ui.wants_frame()
    }

    fn ime_state(&self) -> Option<ImeState> {
        self.ui.ime_state()
    }

    fn a11y_tree(&mut self) -> Option<A11yTree> {
        self.ui.a11y_tree()
    }

    fn a11y_action(&mut self, action: &A11yAction) {
        self.ui.a11y_action(action);
    }
}

/// `--snapshot out.png`: show the home feed the Spinwave app cached on disk,
/// download its art, and save one offscreen frame at 1280×800 pt (2x). No
/// window, no audio, and no keychain access (so no prompt); for checking the
/// screen when no display is available.
fn snapshot(out: &std::path::Path) -> Result<(), String> {
    let player: Shared = Rc::new(RefCell::new(Player::new()));
    let ui_player = player.clone();
    let mut h =
        rugkit::Harness::from_ui(Ui::new(move || screen(ui_player)), Size::new(1280.0, 800.0));
    if !player.borrow_mut().show_cached_home() {
        return Err("no cached home feed (open the Spinwave app once first)".into());
    }
    if std::env::args().any(|a| a == "--as-playing") {
        player.borrow_mut().preview_now_playing(0);
    }
    let started = Instant::now();
    let mut settled_at = None;
    while started.elapsed() < std::time::Duration::from_secs(40) {
        player.borrow_mut().pump();
        player.borrow().s.art_version.set(art::version());
        h.step(1.0 / 60.0);
        let settled = player.borrow().list_settled();
        if settled && settled_at.is_none() {
            settled_at = Some(Instant::now());
        }
        // Give thumbnails a few seconds to download and decode.
        if settled_at.is_some_and(|t| t.elapsed() > std::time::Duration::from_secs(6)) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let mut renderer = rugkit::OffscreenRenderer::new()?;
    let (w, h_px, rgba) = h.render_offscreen(&mut renderer, SURFACE)?;
    let img = image::RgbaImage::from_raw(w, h_px, rgba).ok_or("bad frame")?;
    img.save(out).map_err(|e| e.to_string())?;
    let p = player.borrow();
    eprintln!(
        "snapshot {}x{} list={:?} rows={}",
        w,
        h_px,
        p.s.list_status.get_untracked(),
        p.s.songs.get_untracked().len()
    );
    Ok(())
}

fn main() -> Result<(), rugkit::Error> {
    let launched = Instant::now();
    #[cfg(feature = "diag")]
    diag::start();
    load_fonts();
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--snapshot") {
        let out = args
            .get(i + 1)
            .map(PathBuf::from)
            .unwrap_or_else(|| "spinwave.png".into());
        if let Err(e) = snapshot(&out) {
            eprintln!("snapshot failed: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let player: Shared = Rc::new(RefCell::new(Player::new()));
    // No keychain access at all (so no prompt): cached home feed only.
    let offline = args.iter().any(|a| a == "--offline")
        || std::env::var_os("SPINWAVE_OFFLINE").is_some_and(|v| v == "1");
    player.borrow_mut().set_offline(offline);
    if offline && args.iter().any(|a| a == "--simulate-playing") {
        // Needs the cached home rows, which `attach` shows; start after it.
        player.borrow_mut().simulate_on_attach();
    }
    let ui_player = player.clone();
    let app = Spinwave {
        ui: Ui::new(move || screen(ui_player)),
        player,
        launched,
        first_frame: false,
        art_seen: 0,
        selftest: std::env::var_os("SPINWAVE_SELFTEST").map(|_| selftest::SelfTest::new()),
    };
    rugkit::run(
        WindowOptions {
            title: "Spinwave".into(),
            size: Size::new(1280.0, 800.0),
            background: SURFACE,
            ..WindowOptions::default()
        },
        app,
    )
}
