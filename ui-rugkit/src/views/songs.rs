//! Song rows: painted, so a list of thousands costs what's on screen.

use std::cell::Cell;
use std::rc::Rc;

use rugkit::prelude::*;
use rugkit::{CanvasView, VirtualList};

use super::parts::{paint_art, painted, painted_glyph};
use super::Ctx;
use crate::colors::colors;
use crate::models::{self, Track};
use crate::state::{Rows, Source};

pub const ROW: f64 = 64.0;
/// The menu button at the end of a row.
const MENU_ZONE: f64 = 56.0;
/// Rows before the end of a playlist at which its next page is fetched.
const LOAD_AHEAD: usize = 12;

/// Paints one row: picture, title, artist, length and the menu button.
fn row_painter() -> impl Fn(&mut Painter<'_>, &Track, Rect, bool) {
    let c = colors();
    let title = painted(15.0, c.on_surface);
    let playing = painted(15.0, c.primary);
    let detail = painted(13.0, c.on_surface_variant);
    let menu = painted_glyph(20.0, c.on_surface_variant);
    let heights = Cell::new(None::<(f64, f64, f64)>);
    move |p, song, rect, current| {
        let (title_h, detail_h, menu_h) = heights.get().unwrap_or_else(|| {
            let mut height = |text, style| p.measure_text(text, None, style).height;
            let measured = (
                height("Ag", &title),
                height("Ag", &detail),
                height("more_vert", &menu),
            );
            heights.set(Some(measured));
            measured
        });
        let art = Rect::from_xywh(rect.x0 + 16.0, rect.y0 + 8.0, 48.0, 48.0);
        let url = models::small_thumbnail_url(&song.thumbnail_url);
        paint_art(p, art, 10.0, &url, c.container_highest);

        let length_w = p.measure_text(&song.duration, None, &detail).width;
        let length_x = rect.x1 - MENU_ZONE - length_w;
        let x = art.x1 + 14.0;
        let width = (length_x - 14.0 - x).max(0.0);
        let top = rect.y0 + (ROW - title_h - detail_h) / 2.0;
        let name = if current { &playing } else { &title };
        p.text_elided(&song.title, Point::new(x, top), width, name);
        p.text_elided(&song.artist, Point::new(x, top + title_h), width, &detail);
        p.text(
            &song.duration,
            Point::new(length_x, rect.y0 + (ROW - detail_h) / 2.0),
            &detail,
        );
        p.text(
            "more_vert",
            Point::new(rect.x1 - MENU_ZONE + 16.0, rect.y0 + (ROW - menu_h) / 2.0),
            &menu,
        );
    }
}

/// A scrolling list of songs that fills its parent.
pub fn song_list(cx: &Ctx, rows: Signal<Rows>, source: Source) -> VirtualList {
    let s = cx.s;
    let paint = row_painter();
    let right_edge = Rc::new(Cell::new(0.0));
    let painted_edge = right_edge.clone();
    let near_end = cx.near_end.clone();
    let (app, pointer) = (cx.app.clone(), cx.pointer.clone());
    virtual_list(
        move || {
            // The list repaints when this closure's signals change, not when
            // those its rows read do; covers arrive after the rows.
            let _ = s.art_version.get();
            rows.with(|rows| rows.len())
        },
        ROW,
        move |p, i, rect| {
            let rows = rows.get_untracked();
            let Some(song) = rows.get(i) else { return };
            painted_edge.set(rect.x1);
            if source == Source::Playlist && i + LOAD_AHEAD >= rows.len() {
                near_end.set(true);
            }
            let current = s.video_id.with_untracked(|id| *id == song.video_id);
            paint(p, song, rect, current);
        },
    )
    .hover_background(colors().container_high)
    .on_row_click(move |i| {
        let at = pointer.get();
        let mut app = app.borrow_mut();
        if at.x >= right_edge.get() - MENU_ZONE {
            app.open_menu(source, i, at.x, at.y);
        } else {
            app.play_row(source, i);
        }
    })
    .fill_width()
    .height(0.0)
    .grow(1.0)
}

/// All of a short list, inside a scrolling page.
pub fn song_rows(cx: &Ctx, rows: Signal<Rows>, source: Source) -> CanvasView {
    let s = cx.s;
    let c = colors();
    let paint = row_painter();
    let hovered = signal(None::<usize>);
    let width = Rc::new(Cell::new(0.0));
    let painted_width = width.clone();
    let row_at = move |y: f64| {
        let row = (y / ROW).floor();
        (row >= 0.0 && (row as usize) < rows.with_untracked(|r| r.len())).then_some(row as usize)
    };
    let (app, pointer) = (cx.app.clone(), cx.pointer.clone());
    canvas(move |p, rect| {
        let _ = s.art_version.get();
        painted_width.set(rect.width());
        let current = s.video_id.get();
        for (i, song) in rows.get().iter().enumerate() {
            let at = Rect::from_xywh(rect.x0, rect.y0 + i as f64 * ROW, rect.width(), ROW);
            if hovered.get() == Some(i) {
                p.fill_rect(at, 0.0, c.container_high);
            }
            paint(p, song, at, current == song.video_id);
        }
    })
    .on_hover(move |at| hovered.set_if_changed(at.and_then(|at| row_at(at.y))))
    .on_click(move |at| {
        let Some(i) = row_at(at.y) else { return };
        let mut app = app.borrow_mut();
        if at.x >= width.get() - MENU_ZONE {
            app.open_menu(source, i, pointer.get().x, pointer.get().y);
        } else {
            app.play_row(source, i);
        }
    })
    .height(move || rows.with(|rows| rows.len()) as f64 * ROW)
    .fill_width()
}
