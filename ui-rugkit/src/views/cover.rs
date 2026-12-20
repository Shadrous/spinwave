//! The now-playing cover, with lyrics over it on request.

use rugkit::prelude::*;
use rugkit::Stack;

use super::parts::{artwork, label, paint_art};
use super::Ctx;
use crate::colors::colors;
use crate::models;
use crate::state::{Signals, COVER_WIDTH, GAP, TITLE_BAR};

/// The pane's height: the window's, without the title bar and the margin.
pub fn height(s: Signals) -> f64 {
    (s.window.get().height - TITLE_BAR - GAP).max(0.0)
}

/// Shown only while a song is on the player ([`cover_shown`](crate::state::Signals::cover_shown)).
pub fn cover_pane(cx: &Ctx) -> Stack {
    let c = colors();
    let s = cx.s;
    let empty = c.container_low;
    let art = canvas(move |p, rect| {
        let _ = s.art_version.get();
        if !s.low_performance.get() {
            let url = models::hires_thumbnail_url(&s.cover_url.get());
            paint_art(p, rect, 0.0, &url, empty);
        }
    });
    let place = row((label(
        move || {
            let (position, length) = s.queue_pos.get();
            format!("Track {position} of {length}")
        },
        13.0,
    )
    .weight(FontWeight::MEDIUM)
    .color(c.inverse_on_surface),))
    .height(30.0)
    .padding(Insets::symmetric(0.0, 12.0))
    .radius(15.0)
    .background(c.inverse_surface)
    .visible(move || s.queue_pos.get().1 > 0 && !s.lyrics_on.get());
    let note = label(move || s.lyrics_note.get(), 18.0)
        .weight(FontWeight::MEDIUM)
        .color(Color::WHITE);
    zstack((
        // A canvas keeps a fixed size, so size it to the pane.
        art.width(COVER_WIDTH).height(move || height(s)),
        column((place,))
            .align(Align::Start)
            .justify(Justify::Start)
            .padding(12.0),
        zstack((
            super::lyrics::lyrics(cx),
            column((note,))
                .align(Align::Center)
                .justify(Justify::Center)
                .visible(move || !s.lyrics_note.with(String::is_empty)),
        ))
        .background(Color::rgba(0.0, 0.0, 0.0, 0.72))
        .visible(move || s.lyrics_on.get()),
    ))
    .radius(28.0)
    .background(empty)
    .clip()
    .visible(move || s.cover_shown())
}

/// The small cover in the player bar.
pub fn thumbnail(cx: &Ctx, side: f64) -> Stack {
    let s = cx.s;
    row((artwork(s, move || s.cover_url.get(), side, 12.0),)).visible(move || s.has_song())
}
