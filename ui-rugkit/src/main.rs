//! Spinwave on rugkit.
//!
//! The same app as the Qt shell, compiling its non-UI files from `../src`
//! unchanged: session and keyring, the fail-closed Premium gate, YouTube Music
//! loaders, the shuffle queue, the lean audio backend, preferences and the
//! colour table. `controller/` drives them, `state.rs` holds what's on screen
//! as signals, and `views/` draws it. Signing in runs in a separate helper,
//! `bin/spinwave-sign-in.rs`, so this process never loads a web view.
//!
//! Prints `first-frame-ms N` to stderr on the first presented frame.
//!
//! Developer flags: `--offline` (cached lists, no keychain or network),
//! `--offline --simulate-playing`, `--snapshot out.png` (see `snapshot.rs`)
//! and `SPINWAVE_SELFTEST=1` (see `selftest.rs`).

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
#[path = "../../src/media_controls.rs"]
mod media_controls;
#[allow(dead_code, unused_imports)]
#[rustfmt::skip] // shared files keep the Qt app's formatting
#[path = "../../src/models/data.rs"]
mod models;
#[allow(dead_code, unused_imports)]
#[rustfmt::skip] // shared files keep the Qt app's formatting
#[path = "../../src/palette.rs"]
mod palette;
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
#[path = "../../src/prefs.rs"]
mod prefs;
#[allow(dead_code, unused_imports)]
#[rustfmt::skip] // shared files keep the Qt app's formatting
#[path = "../../src/ytmusic/mod.rs"]
mod ytmusic;

mod art;
mod colors;
mod controller;
#[cfg(feature = "diag")]
mod diag;
mod selftest;
mod snapshot;
mod state;
mod views;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use rugkit::prelude::*;
use rugkit::{A11yAction, A11yTree, ImeState, InputEvent, Ui, WakeHandle, WindowCommand};

use controller::Controller;
use state::Screen;
use views::Ctx;

struct Spinwave {
    ui: Ui,
    cx: Ctx,
    launched: Instant,
    first_frame: bool,
    system_dark: bool,
    /// The seed and darkness the view was built with.
    theme: (String, bool),
    close: bool,
    selftest: Option<selftest::SelfTest>,
}

impl Spinwave {
    fn new(cx: Ctx) -> Self {
        let system_dark = true;
        let theme = chosen_theme(&cx, system_dark);
        colors::apply(&theme.0, theme.1);
        let view = cx.clone();
        Self {
            ui: Ui::new_reloadable(move || view, views::window),
            cx,
            launched: Instant::now(),
            first_frame: false,
            system_dark,
            theme,
            close: false,
            selftest: None,
        }
    }

    /// Move finished background work (session, lists, playback, art) into
    /// signals and advance the position.
    fn apply_background_work(&mut self) {
        let mut app = self.cx.app.borrow_mut();
        app.pump();
        if let Some(test) = self.selftest.as_mut() {
            test.tick(&mut app);
        }
        drop(app);
        self.cx.lyrics.update(&self.cx.s);
        self.note_new_art();
    }

    /// Redraw the covers when one was downloaded or decoded. rugkit wakes the
    /// window after decoding an image but doesn't ask for a frame itself.
    fn note_new_art(&mut self) {
        let decoded = rugkit::images::image_cache_stats().images;
        let version = (art::version(), decoded);
        self.cx.s.art_version.set_if_changed(version);
    }

    /// Views read colours while they're built, so a new choice rebuilds them.
    fn apply_theme(&mut self) {
        let chosen = chosen_theme(&self.cx, self.system_dark);
        if chosen != self.theme {
            palette::save(
                &self.cx.s.seed.get_untracked(),
                &self.cx.s.appearance.get_untracked(),
            );
            colors::apply(&chosen.0, chosen.1);
            self.theme = chosen;
            self.ui.reload_view();
        }
    }

    fn menu_action(&mut self, id: &str) {
        let mut app = self.cx.app.borrow_mut();
        match id {
            "settings" => app.go(Screen::Settings),
            "home" => app.go(Screen::Home),
            "library" => app.go(Screen::Library),
            "history" => app.go(Screen::History),
            "play" => app.toggle_play(),
            "next" => app.next(),
            "previous" => app.prev(),
            "queue" => app.toggle_queue(),
            // Closing the last window ends the app and saves the queue.
            "quit" | "close" => self.close = true,
            _ => {}
        }
    }
}

fn chosen_theme(cx: &Ctx, system_dark: bool) -> (String, bool) {
    let dark = cx.s.appearance.with_untracked(|a| match a.as_str() {
        "system" => system_dark,
        appearance => appearance == "dark",
    });
    (cx.s.seed.get_untracked(), dark)
}

impl App for Spinwave {
    fn attach(&mut self, wake: WakeHandle) {
        art::set_wake(wake.clone());
        self.cx.app.borrow_mut().attach(wake.clone());
        self.ui.attach(wake);
    }

    /// A wake (worker result, art download, position tick): apply it, and
    /// draw only if that changed something on screen.
    fn woken(&mut self) -> bool {
        self.apply_background_work();
        let frame = self.ui.woken();
        self.note_new_art();
        frame || self.ui.wants_frame()
    }

    fn event(&mut self, event: &InputEvent) {
        match event {
            InputEvent::PointerMove(at)
            | InputEvent::PointerDown(at, _)
            | InputEvent::PointerUp(at, _) => self.cx.pointer.set(*at),
            InputEvent::KeyDown {
                key: Key::Escape, ..
            } if self.cx.s.menu.with_untracked(Option::is_some) => {
                self.cx.s.menu.set(None);
                return;
            }
            InputEvent::MenuAction(id) => self.menu_action(id),
            _ => {}
        }
        self.ui.event(event);
        if let InputEvent::AppearanceChanged(appearance) = event {
            self.system_dark = appearance.scheme == ColorScheme::Dark;
            // rugkit just switched to its own palette; keep the chosen one.
            let (seed, dark) = chosen_theme(&self.cx, self.system_dark);
            colors::apply(&seed, dark);
        }
        self.apply_theme();
    }

    fn draw(&mut self, painter: &mut Painter<'_>, frame: &FrameInfo) {
        self.cx.s.window.set_if_changed(frame.size);
        let dark = frame.appearance.scheme == ColorScheme::Dark;
        if dark != self.system_dark {
            self.system_dark = dark;
            self.apply_theme();
        }
        // Frames also come from input and animation; cheap when nothing is new.
        self.apply_background_work();
        self.cx.lyrics.lay_out(painter, &self.cx.s);
        let calm = self.cx.s.low_performance.get_untracked();
        let frame = FrameInfo {
            reduce_motion: frame.reduce_motion || calm,
            ..*frame
        };
        self.ui.draw(painter, &frame);
        if self.cx.near_end.take() {
            self.cx.app.borrow_mut().load_more_songs();
        }
    }

    fn frame_presented(&mut self, _frame: &FrameInfo) {
        if !self.first_frame {
            self.first_frame = true;
            eprintln!("first-frame-ms {}", self.launched.elapsed().as_millis());
        }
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

    fn take_commands(&mut self) -> Vec<WindowCommand> {
        let mut commands = self.ui.take_commands();
        if self.close {
            commands.push(WindowCommand::CloseWindow);
        }
        commands
    }
}

fn menu_bar() -> MenuBar {
    let item = |id: &str, name: &str, key: &str| {
        let item = MenuItem::new(id, name);
        if key.is_empty() {
            item
        } else {
            item.shortcut(Shortcut::cmd(key))
        }
    };
    MenuBar::new()
        .submenu(
            Submenu::new("Spinwave")
                .standard(StandardMenuItem::About)
                .separator()
                .item(item("settings", "Settings…", ","))
                .separator()
                .standard(StandardMenuItem::Hide)
                .standard(StandardMenuItem::HideOthers)
                .standard(StandardMenuItem::ShowAll)
                .separator()
                .item(item("quit", "Quit Spinwave", "q")),
        )
        .submenu(
            Submenu::new("Edit")
                .standard(StandardMenuItem::Cut)
                .standard(StandardMenuItem::Copy)
                .standard(StandardMenuItem::Paste)
                .standard(StandardMenuItem::SelectAll),
        )
        .submenu(
            Submenu::new("Go")
                .item(item("home", "Home", "1"))
                .item(item("library", "Library", "2"))
                .item(item("history", "History", "3")),
        )
        .submenu(
            Submenu::new("Playback")
                .item(item("play", "Play or Pause", "p"))
                .item(item("next", "Next", "]"))
                .item(item("previous", "Previous", "["))
                .separator()
                .item(item("queue", "Show Queue", "u")),
        )
        .submenu(
            Submenu::new("Window")
                .standard(StandardMenuItem::Minimize)
                .item(item("close", "Close Window", "w")),
        )
}

fn main() -> Result<(), rugkit::Error> {
    #[cfg(feature = "diag")]
    diag::start();
    views::load_fonts();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    if has("--snapshot") {
        if let Err(e) = snapshot::run(&args) {
            eprintln!("snapshot failed: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let cx = Ctx::new(Rc::new(RefCell::new(Controller::new())));
    if has("--offline") || std::env::var("SPINWAVE_OFFLINE").as_deref() == Ok("1") {
        cx.app.borrow_mut().set_offline(has("--simulate-playing"));
    }
    let mut app = Spinwave::new(cx);
    if std::env::var_os("SPINWAVE_SELFTEST").is_some() {
        app.cx.app.borrow_mut().start_test();
        app.selftest = Some(selftest::SelfTest::new());
    }
    rugkit::run(
        WindowOptions {
            title: "Spinwave".into(),
            size: app.cx.s.window.get_untracked(),
            background: colors::colors().surface,
            transparent_titlebar: true,
            menu_bar: Some(menu_bar()),
            ..WindowOptions::default()
        },
        app,
    )
}
