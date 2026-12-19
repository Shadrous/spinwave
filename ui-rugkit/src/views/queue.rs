//! Up next, beside the current screen or instead of it in a narrow window.

use rugkit::prelude::*;
use rugkit::Stack;

use super::parts::{insets, label, note, panel, round_button};
use super::{queue_width, songs, Ctx};
use crate::colors::colors;
use crate::controller::Controller;
use crate::state::Source;

pub fn queue_panel(cx: &Ctx) -> Stack {
    let s = cx.s;
    let cx = cx.clone();
    column(keyed(
        move || s.queue_open.get().then_some(()).into_iter().collect(),
        |()| (),
        move |_| {
            panel((
                row((
                    label("Up next", 20.0)
                        .weight(FontWeight::SEMIBOLD)
                        .grow(1.0),
                    round_button("close", "Close queue", 36.0, None, colors().on_surface)
                        .on_click(cx.act(Controller::toggle_queue)),
                ))
                .padding(insets(0.0, 12.0, 0.0, 20.0))
                .fill_width(),
                note("Nothing queued after this song", 14.0)
                    .visible(move || s.queue.with(|rows| rows.is_empty())),
                songs::song_list(&cx, s.queue, Source::Queue),
            ))
            .gap(8.0)
        },
    ))
    .align(Align::Stretch)
    .width(move || queue_width(s))
    .visible(move || s.queue_open.get())
}
