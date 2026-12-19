//! The player: song, transport, seek and volume.

use std::cell::Cell;
use std::rc::Rc;

use rugkit::prelude::*;
use rugkit::Stack;

use super::parts::{glyph, grow, insets, label, note, round_button};
use super::{cover, Ctx};
use crate::colors::colors;
use crate::controller::Controller;
use crate::playback::PlaybackState;

fn time(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

pub fn player_bar(cx: &Ctx) -> Stack {
    column((controls(cx), seek_row(cx)))
        .gap(6.0)
        .align(Align::Stretch)
        .padding(insets(12.0, 18.0, 10.0, 18.0))
        .radius(28.0)
        .background(colors().container_low)
        .fill_width()
}

fn controls(cx: &Ctx) -> Stack {
    let c = colors();
    let s = cx.s;
    let lit = move |on: bool| if on { c.primary } else { c.on_surface_variant };
    let transport = row((
        round_button("shuffle", "Shuffle", 42.0, None, move || {
            lit(s.shuffle.get())
        })
        .on_click(cx.act(Controller::toggle_shuffle)),
        round_button("skip_previous", "Previous", 46.0, None, c.on_surface)
            .on_click(cx.act(Controller::prev)),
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
            54.0,
            Some(c.primary),
            c.on_primary,
        )
        .on_click(cx.act(Controller::toggle_play)),
        round_button("skip_next", "Next", 46.0, None, c.on_surface)
            .on_click(cx.act(Controller::next)),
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
            42.0,
            None,
            move || lit(s.loop_mode.get() != "off"),
        )
        .on_click(cx.act(Controller::cycle_loop)),
    ))
    .gap(6.0);

    let current = move |app: &mut Controller| {
        let id = s.video_id.get_untracked();
        app.toggle_like(&id);
    };
    let extras = row((
        grow(),
        round_button("favorite", "Like", 42.0, None, move || lit(s.liked.get()))
            .on_click(cx.act(current))
            .visible(move || s.has_song() && s.logged_in.get()),
        round_button("mic_external_on", "Lyrics", 42.0, None, move || {
            lit(s.lyrics_on.get())
        })
        .on_click(cx.act(Controller::toggle_lyrics))
        .visible(move || s.cover_shown()),
        round_button("queue_music", "Queue", 42.0, None, move || {
            lit(s.queue_open.get())
        })
        .on_click(cx.act(Controller::toggle_queue)),
    ))
    .gap(4.0)
    .width(0.0)
    .grow(1.0);

    // The title opens the album, the artist the artist's page.
    let link = |view: rugkit::Text, a11y: &str, album: bool| {
        button("")
            .flat()
            .leading(view.elide().grow(1.0))
            .radius(6.0)
            .fill_width()
            .a11y_label(a11y)
            .on_click(cx.act(move |app| app.open_current(album)))
    };
    let song = row((
        cover::thumbnail(cx, 50.0),
        column((
            link(
                label(move || s.title.get(), 15.0).weight(FontWeight::SEMIBOLD),
                "Open album",
                true,
            ),
            link(note(move || s.artist.get(), 13.0), "Open artist", false),
        ))
        .gap(2.0)
        .align(Align::Stretch)
        .grow(1.0)
        .visible(move || s.has_song()),
    ))
    .gap(12.0)
    .width(0.0)
    .grow(1.0);

    row((song, transport, extras)).gap(12.0).fill_width()
}

fn seek_row(cx: &Ctx) -> Stack {
    let c = colors();
    let s = cx.s;
    let app = cx.app.clone();
    // The bar's painted width, for turning a click into a fraction.
    let width = Rc::new(Cell::new(0.0f64));
    let painted = width.clone();
    let bar = canvas(move |p, rect| {
        painted.set(rect.width());
        let (position, duration) = (f64::from(s.position.get()), f64::from(s.duration.get()));
        let done = if duration > 0.0 {
            (position / duration).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let y = rect.y0 + rect.height() / 2.0 - 2.0;
        let mut line = |width: f64, color: Color| {
            p.fill_rect(Rect::from_xywh(rect.x0, y, width, 4.0), 2.0, color);
        };
        line(rect.width(), c.container_highest);
        line(rect.width() * done, c.primary);
    })
    .on_click(move |at| {
        if width.get() > 0.0 {
            app.borrow_mut().seek_fraction(at.x / width.get());
        }
    })
    .height(20.0)
    .grow(1.0);
    // Equal-width digits: a tick must not change a label's width.
    row((
        note(move || time(s.position.get()), 13.0).tabular_numbers(),
        bar,
        note(
            move || {
                let left = s.duration.get().saturating_sub(s.position.get());
                if left == 0 {
                    time(0)
                } else {
                    format!("-{}", time(left))
                }
            },
            13.0,
        )
        .tabular_numbers(),
        glyph("volume_up", 18.0, c.on_surface_variant),
        slider(s.volume, 0.0, 1.0)
            .width(110.0)
            .height(24.0)
            .a11y_label("Volume"),
    ))
    .gap(10.0)
    .fill_width()
}
