//! The library, history and an open playlist.

use rugkit::prelude::*;
use rugkit::Stack;

use super::parts::{
    card_grid, inset, insets, label, note, panel, pill, scrolled, title, SCROLL_INSETS,
};
use super::{play_buttons, songs, Ctx};
use crate::colors::colors;
use crate::controller::Controller;
use crate::state::Source;

/// A screen's title with a line under it.
pub fn heading(name: impl rugkit::IntoProp<String>, status: Signal<String>) -> Stack {
    column((
        title(name, 40.0),
        note(move || status.get(), 14.0)
            .elide()
            .fill_width()
            .visible(move || status.with(|s| !s.is_empty())),
    ))
    .gap(2.0)
    .align(Align::Start)
    .padding(insets(0.0, 8.0, 0.0, 8.0))
    .fill_width()
}

/// What the library shows until there's a Premium account.
fn locked(cx: &Ctx) -> Stack {
    let c = colors();
    let s = cx.s;
    column((
        label(
            move || {
                if s.logged_in.get() {
                    "YouTube Music Premium is required".to_string()
                } else {
                    "Sign in to see your playlists and history".to_string()
                }
            },
            18.0,
        )
        .weight(FontWeight::MEDIUM),
        pill("login", "Sign in", Some((c.primary, c.on_primary)))
            .on_click(cx.act(Controller::sign_in))
            .visible(move || !s.logged_in.get()),
        pill("diamond", "About Premium", Some((c.primary, c.on_primary)))
            .on_click(move || s.upgrade_open.set(true))
            .visible(move || s.logged_in.get()),
    ))
    .gap(16.0)
    .justify(Justify::Center)
    .height(260.0)
    .fill_width()
}

/// Whether there's something to show: an account, or saved rows offline.
fn open(cx: &Ctx) -> impl Fn() -> bool + Copy + 'static {
    let s = cx.s;
    move || s.premium.get() || s.playlists.with(|p| !p.is_empty())
}

pub fn library(cx: &Ctx) -> Stack {
    let s = cx.s;
    let open = open(cx);
    scrolled(
        column((
            heading("Library", s.library_status),
            locked(cx).visible(move || !open()),
            column((
                card_grid(cx, s.playlists),
                inset(
                    label("Recent", 20.0).weight(FontWeight::SEMIBOLD),
                    insets(8.0, 0.0, 0.0, 8.0),
                )
                .visible(move || s.recents.with(|r| !r.is_empty())),
                card_grid(cx, s.recents),
            ))
            .gap(14.0)
            .align(Align::Stretch)
            .fill_width()
            .visible(open),
        ))
        .gap(16.0)
        .padding(SCROLL_INSETS),
    )
}

pub fn history(cx: &Ctx) -> Stack {
    let s = cx.s;
    let open = open(cx);
    column((
        heading("Recently played", s.library_status),
        locked(cx).visible(move || !open()),
        play_buttons(cx, Source::History)
            .padding(insets(0.0, 8.0, 0.0, 8.0))
            .visible(open),
        panel((songs::song_list(cx, s.history, Source::History),)).visible(open),
    ))
    .gap(12.0)
}

pub fn playlist(cx: &Ctx) -> Stack {
    let s = cx.s;
    column((
        row((pill("arrow_back", "Back", None).on_click(cx.act(Controller::back)),)),
        heading(move || s.playlist_title.get(), s.playlist_status),
        play_buttons(cx, Source::Playlist).padding(insets(0.0, 8.0, 0.0, 8.0)),
        panel((songs::song_list(cx, s.playlist_songs, Source::Playlist),)),
    ))
    .gap(12.0)
}
