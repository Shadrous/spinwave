//! An artist or album.

use std::rc::Rc;

use rugkit::prelude::*;
use rugkit::Stack;

use super::parts::{
    artwork, card_grid, inset, insets, label, note, panel, pill, scrolled, title, Fill,
    SCROLL_INSETS,
};
use super::{play_buttons, songs, Ctx};
use crate::colors::colors;
use crate::controller::Controller;
use crate::state::{CardKind, PageInfo, Source};

pub fn page(cx: &Ctx) -> Stack {
    let s = cx.s;
    let body_cx = cx.clone();
    column((
        row((pill("arrow_back", "Back", None).on_click(cx.act(Controller::back)),)),
        note(move || s.page_status.get(), 14.0)
            .visible(move || s.page_status.with(|status| !status.is_empty())),
        column(keyed(
            move || s.page.get().into_iter().collect(),
            |page| page.id.clone(),
            move |page| {
                let page = page.get_untracked();
                match page.kind {
                    // Albums can be long: a list that paints what's visible.
                    CardKind::Album => column((
                        header(&body_cx, &page),
                        panel((songs::song_list(&body_cx, s.page_songs, Source::Page),)),
                    ))
                    .gap(12.0)
                    .fill(),
                    _ => scrolled(artist(&body_cx, &page)),
                }
            },
        ))
        .fill(),
    ))
    .gap(12.0)
}

fn header(cx: &Ctx, page: &PageInfo) -> Stack {
    let album = page.kind == CardKind::Album;
    let art = page.art.clone();
    let artist_id = page.artist_id.clone();
    column((
        row((
            artwork(
                cx.s,
                move || art.clone(),
                132.0,
                if album { 20.0 } else { 66.0 },
            ),
            column((
                title(page.title.clone(), 40.0),
                button(page.artist.clone())
                    .flat()
                    .label_family(super::parts::text_font())
                    .label_size(15.0)
                    .label_color(colors().primary)
                    .padding(Insets::symmetric(2.0, 0.0))
                    .radius(6.0)
                    .on_click(cx.act(move |app| app.open_page("artist", &artist_id)))
                    .disabled(page.artist_id.is_empty())
                    .visible(!page.artist.is_empty()),
                note(page.subtitle.clone(), 14.0).elide().fill_width(),
            ))
            .gap(6.0)
            .align(Align::Start)
            .grow(1.0),
        ))
        .gap(18.0)
        .fill_width(),
        play_buttons(cx, Source::Page),
    ))
    .gap(14.0)
    .align(Align::Stretch)
    .padding(insets(0.0, 8.0, 0.0, 8.0))
    .fill_width()
}

/// An artist's top songs and shelves, in one scrolling column.
fn artist(cx: &Ctx, page: &PageInfo) -> Stack {
    let s = cx.s;
    let songs = column((
        inset(
            label("Top songs", 20.0).weight(FontWeight::SEMIBOLD),
            insets(4.0, 0.0, 8.0, 18.0),
        ),
        songs::song_rows(cx, s.page_songs, Source::Page),
    ))
    .align(Align::Stretch)
    .padding(insets(12.0, 0.0, 8.0, 0.0))
    .radius(28.0)
    .background(colors().container_low)
    .clip()
    .fill_width()
    .visible(move || s.page_songs.with(|rows| !rows.is_empty()));
    let shelves: Vec<Stack> = page
        .shelves
        .iter()
        .map(|(name, cards)| {
            column((
                inset(
                    label(name.clone(), 20.0).weight(FontWeight::SEMIBOLD),
                    insets(0.0, 0.0, 0.0, 8.0),
                ),
                card_grid(cx, signal(Rc::new(cards.clone()))),
            ))
            .gap(10.0)
            .align(Align::Stretch)
            .fill_width()
        })
        .collect();
    column((
        header(cx, page),
        songs,
        column(shelves).gap(18.0).align(Align::Stretch).fill_width(),
    ))
    .gap(16.0)
    .padding(SCROLL_INSETS)
}
