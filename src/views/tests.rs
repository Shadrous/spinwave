//! The real views, driven by clicks and keys without a window. Offline, so
//! nothing reaches the network, the keychain or the saved queue.

use std::cell::RefCell;
use std::rc::Rc;

use rugkit::prelude::*;
use rugkit::{Harness, InputEvent, Ui, WindowCommand};

use super::{window, Ctx};
use crate::controller::Controller;
use crate::models::Track;
use crate::state::{Card, CardKind, PageInfo, Screen};

pub(super) fn app() -> (Ctx, Harness) {
    let size = Size::new(1200.0, 1000.0);
    let cx = Ctx::new(Rc::new(RefCell::new(Controller::new())));
    cx.app.borrow_mut().set_offline(false);
    cx.s.window.set(size);
    let songs = (0..100).map(|i| Track {
        title: format!("Song {i}"),
        artist: "Someone".into(),
        video_id: format!("video{i}"),
        ..Track::default()
    });
    cx.s.songs.set(Rc::new(songs.collect()));
    let view = cx.clone();
    let mut ui = Harness::from_ui(Ui::new_reloadable(move || view, window), size);
    ui.settle();
    (cx, ui)
}

/// Click as the app does: the pointer's place is noted before the view sees
/// the event.
fn click(cx: &Ctx, ui: &mut Harness, x: f64, y: f64) {
    // Heights are for the Mac's 32-pixel strip at the top.
    let at = Point::new(x, y - 32.0 + crate::state::TITLE_BAR);
    cx.pointer.set(at);
    ui.click_point(at);
    ui.settle();
}

fn press(ui: &mut Harness, label: &str) {
    ui.click_label(label);
    ui.settle();
}

#[test]
fn the_rail_opens_every_screen() {
    let (cx, mut ui) = app();
    for (label, screen) in [
        ("Library", Screen::Library),
        ("History", Screen::History),
        ("Settings", Screen::Settings),
        ("Home", Screen::Home),
    ] {
        press(&mut ui, label);
        assert_eq!(cx.s.screen.get_untracked(), screen);
    }
}

#[test]
fn a_rows_menu_opens_acts_and_closes() {
    let (cx, mut ui) = app();
    let menu = |cx: &Ctx| cx.s.menu.get_untracked();
    cx.app.borrow_mut().preview_playing();
    ui.settle();
    // The dots at the end of the second row.
    click(&cx, &mut ui, 1200.0 - 12.0 - 30.0, 414.0);
    let song = menu(&cx).expect("the menu opened").song;
    assert_eq!(song.title, "Song 1");

    press(&mut ui, "Add to queue");
    assert_eq!(cx.s.toast.get_untracked(), "Added to the queue");
    assert!(menu(&cx).is_none(), "choosing an action closes the menu");

    click(&cx, &mut ui, 1200.0 - 12.0 - 30.0, 414.0);
    assert!(menu(&cx).is_some());
    click(&cx, &mut ui, 600.0, 414.0);
    assert!(menu(&cx).is_none(), "a click elsewhere closes it");
    assert!(cx.s.error.get_untracked().is_empty(), "and plays nothing");
}

#[test]
fn a_click_on_a_row_plays_it() {
    let (cx, mut ui) = app();
    click(&cx, &mut ui, 400.0, 350.0);
    assert!(cx.s.error.get_untracked().starts_with("Offline"));
    assert!(cx.s.menu.get_untracked().is_none());
}

#[test]
fn the_player_shows_the_song_and_its_panels() {
    let (cx, mut ui) = app();
    assert!(!cx.s.cover_shown(), "no cover without a song");
    cx.app.borrow_mut().preview_playing();
    ui.settle();
    assert!(cx.s.cover_shown());
    assert_eq!(cx.s.title.get_untracked(), "Song 0");
    press(&mut ui, "Queue");
    assert!(cx.s.queue_open.get_untracked());
    press(&mut ui, "Close queue");
    assert!(!cx.s.queue_open.get_untracked());
    for label in [
        "Shuffle",
        "Repeat",
        "Lyrics",
        "Play or pause",
        "Next",
        "Previous",
    ] {
        press(&mut ui, label);
    }
    assert!(cx.s.lyrics_on.get_untracked());
}

#[test]
fn pages_open_with_their_songs_and_cards() {
    let (cx, mut ui) = app();
    let card = Card {
        kind: CardKind::Album,
        id: "album".into(),
        title: "An album card".into(),
        subtitle: String::new(),
        art: String::new(),
    };
    for kind in [CardKind::Artist, CardKind::Album] {
        cx.s.page_songs.set(cx.s.songs.get_untracked());
        cx.s.page.set(Some(Rc::new(PageInfo {
            kind,
            id: format!("{kind:?}"),
            title: format!("{kind:?} page"),
            subtitle: String::new(),
            art: String::new(),
            artist: "Someone".into(),
            artist_id: "someone".into(),
            shelves: vec![("Albums".into(), vec![card.clone()])],
        })));
        cx.s.screen.set(Screen::Page);
        ui.settle();
        assert!(ui.by_label(&format!("{kind:?} page")).is_some());
    }
    press(&mut ui, "Back");
    assert_eq!(cx.s.screen.get_untracked(), Screen::Home);
}

#[test]
fn choosing_a_colour_survives_rebuilding_the_view() {
    let (cx, mut ui) = app();
    press(&mut ui, "Settings");
    press(&mut ui, "Light");
    assert_eq!(cx.s.appearance.get_untracked(), "light");
    let (seed, light) = (cx.s.seed.get_untracked(), false);
    crate::colors::apply(&seed, light);
    assert!(ui.reload_view());
    ui.settle();
    assert_eq!(cx.s.screen.get_untracked(), Screen::Settings);
    assert!(ui.by_label("Settings").is_some());
}

#[test]
fn dialogs_open_and_close() {
    let (cx, mut ui) = app();
    press(&mut ui, "Account");
    press(&mut ui, "Use a cookie instead");
    assert!(cx.s.cookie_open.get_untracked());
    press(&mut ui, "Close");
    assert!(!cx.s.cookie_open.get_untracked());
}

#[test]
fn search_is_typed_and_cleared() {
    let (cx, mut ui) = app();
    press(&mut ui, "Search songs, artists, albums");
    ui.type_text("hello");
    assert_eq!(cx.query.get_untracked(), "hello");
    ui.press_key(Key::Enter);
    assert!(cx.s.toast.get_untracked().starts_with("Offline"));
    press(&mut ui, "Clear search");
    assert!(cx.query.get_untracked().is_empty());
}

#[test]
fn a_narrow_window_puts_the_queue_in_place_of_the_screen() {
    let (cx, mut ui) = app();
    cx.s.queue_open.set(true);
    assert!(!cx.s.queue_alone());
    cx.s.window.set(Size::new(820.0, 640.0));
    ui.send(InputEvent::PointerMove(Point::new(1.0, 1.0)));
    ui.settle();
    assert!(cx.s.queue_alone());
    assert!(!cx.s.cover_shown());
}

#[test]
fn a_cover_that_arrives_late_is_drawn() {
    let (cx, mut ui) = app();
    for screen in [Screen::Home, Screen::History] {
        cx.s.history.set(cx.s.songs.get_untracked());
        cx.s.screen.set(screen);
        ui.settle();
        assert!(!ui.wants_frame());
        cx.s.art_version.update(|version| version.1 += 1);
        assert!(ui.wants_frame(), "{screen:?}");
    }
}

#[test]
fn the_strip_at_the_top_moves_the_window() {
    let (_cx, mut ui) = app();
    ui.take_commands();
    ui.click_point(Point::new(600.0, 10.0));
    assert_eq!(ui.take_commands(), vec![WindowCommand::DragWindow]);
}

#[test]
fn a_like_stays_when_an_older_liked_list_arrives() {
    let (cx, mut ui) = app();
    cx.app.borrow_mut().preview_playing();
    cx.s.logged_in.set(true);
    ui.settle();
    press(&mut ui, "Like");
    assert!(cx.s.liked.get_untracked());
    for _ in 0..2 {
        cx.app.borrow_mut().finish_liked(Default::default());
        assert!(cx.s.liked.get_untracked());
    }
    press(&mut ui, "Like");
    assert!(!cx.s.liked.get_untracked(), "a second click takes it back");
}

#[test]
fn the_seek_bar_never_reaches_the_end_of_the_song() {
    let (cx, mut ui) = app();
    cx.app.borrow_mut().preview_playing();
    ui.settle();
    let length = cx.s.duration.get_untracked();
    for (fraction, at) in [(0.0, 0), (0.5, length / 2), (1.0, length - 2)] {
        cx.app.borrow_mut().seek_fraction(fraction);
        assert_eq!(cx.s.position.get_untracked(), at);
        assert_eq!(cx.s.title.get_untracked(), "Song 0");
    }
}

#[test]
fn low_performance_mode_rests_between_ticks() {
    let (cx, mut ui) = app();
    cx.app.borrow_mut().preview_playing();
    cx.s.position.set(10);
    ui.settle();
    assert!(cx.s.cover_shown());
    cx.s.position.set(11);
    assert!(ui.woken(), "the time moves every second");

    cx.s.low_performance.set(true);
    ui.settle();
    assert!(!cx.s.cover_shown());
    for (second, draws) in [(12, false), (14, false), (15, true), (16, false)] {
        cx.s.position.set(second);
        assert_eq!(ui.woken(), draws, "second {second}");
        ui.settle();
    }
    press(&mut ui, "Lyrics");
    assert!(cx.s.cover_shown(), "the pane still opens for lyrics");
}
