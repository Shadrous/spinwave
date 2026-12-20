//! The screen: rail, cover pane, the current screen, queue and player bar,
//! with the menu, messages and dialogs on top.

mod cover;
mod library;
mod lyrics;
mod overlays;
mod page;
mod parts;
mod player_bar;
mod queue;
mod rail;
mod settings;
mod songs;
#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use rugkit::prelude::*;
use rugkit::{text_input, Stack};

use crate::colors::colors;
use crate::controller::Controller;
use crate::state::{Screen, Signals, Source, GAP, QUEUE_WIDTH, TITLE_BAR};
pub use parts::load_fonts;
use parts::{grow, insets, label, pill, round_button, title, Fill};

/// What every view needs. Survives a view rebuild (a colour change).
#[derive(Clone)]
pub struct Ctx {
    pub app: Rc<RefCell<Controller>>,
    pub s: Signals,
    /// Last pointer position in the window: lists report only the row that
    /// was clicked, not where in it.
    pub pointer: Rc<Cell<Point>>,
    /// Set while painting when the open playlist is scrolled near its end.
    pub near_end: Rc<Cell<bool>>,
    pub lyrics: Rc<lyrics::Follow>,
    /// The search field's text.
    query: Signal<String>,
}

impl Ctx {
    pub fn new(app: Rc<RefCell<Controller>>) -> Self {
        let s = app.borrow().s;
        Self {
            app,
            s,
            pointer: Rc::new(Cell::new(Point::ZERO)),
            near_end: Rc::new(Cell::new(false)),
            lyrics: Rc::default(),
            query: signal(String::new()),
        }
    }

    /// Run `f` on the controller from a click handler.
    fn act(&self, f: impl Fn(&mut Controller) + 'static) -> impl Fn() + 'static {
        let app = self.app.clone();
        move || f(&mut app.borrow_mut())
    }
}

/// The whole window.
pub fn window(cx: &Ctx) -> Stack {
    let panes = row((
        rail::rail(cx),
        cover::cover_pane(cx),
        column((
            search_bar(cx),
            row((screens(cx), queue::queue_panel(cx)))
                .gap(GAP)
                .align(Align::Stretch)
                .fill_width()
                .grow(1.0)
                .height(0.0),
            player_bar::player_bar(cx),
        ))
        .gap(GAP)
        .align(Align::Stretch)
        .grow(1.0),
    ))
    .gap(GAP)
    .padding(insets(0.0, GAP, GAP, GAP))
    .align(Align::Stretch)
    .fill_width()
    .height(0.0)
    .grow(1.0);
    // The window has no title bar of its own: the app's background runs to
    // the top, and this strip moves the window.
    let page = column((column(()).height(TITLE_BAR).fill_width().draggable(), panes))
        .align(Align::Stretch);
    let s = cx.s;
    zstack((
        // Sizes the stack to the window; everything else fills it.
        column(())
            .width(move || s.window.get().width)
            .height(move || s.window.get().height)
            .no_animation(),
        page,
        overlays::toast(cx),
        overlays::song_menu(cx),
        overlays::sign_in_dialog(cx),
        overlays::cookie_dialog(cx),
        overlays::upgrade_dialog(cx),
    ))
}

/// The current screen, built when it's opened and dropped when it's left.
fn screens(cx: &Ctx) -> Stack {
    let s = cx.s;
    let cx = cx.clone();
    column(keyed(
        move || vec![s.screen.get()],
        |screen| *screen,
        move |screen| {
            match screen.get_untracked() {
                Screen::Home => home(&cx),
                Screen::Library => library::library(&cx),
                Screen::History => library::history(&cx),
                Screen::Playlist => library::playlist(&cx),
                Screen::Page => page::page(&cx),
                Screen::Settings => settings::settings(&cx),
            }
            .fill()
        },
    ))
    .align(Align::Stretch)
    .grow(1.0)
    .visible(move || !s.queue_alone())
}

fn search_bar(cx: &Ctx) -> Stack {
    let c = colors();
    let query = cx.query;
    let submit = cx.app.clone();
    // The field is the bar itself, with its icon and clear button on top.
    zstack((
        text_input(query)
            .placeholder("Search songs, artists, albums")
            .size(16.0)
            .on_submit(move |q| submit.borrow_mut().search(&q))
            .padding(insets(14.0, 56.0, 14.0, 52.0))
            .height(52.0)
            .radius(26.0)
            .fill_width(),
        row((
            parts::glyph("search", 24.0, c.on_surface),
            grow(),
            round_button("close", "Clear search", 36.0, None, c.on_surface)
                .on_click(cx.act(move |app| {
                    query.set(String::new());
                    app.search("");
                }))
                .visible(move || query.with(|q| !q.is_empty())),
        ))
        .padding(insets(0.0, 8.0, 0.0, 16.0)),
    ))
    .height(52.0)
    .fill_width()
}

// ---- Home and search results ----------------------------------------------------------------

fn home(cx: &Ctx) -> Stack {
    let s = cx.s;
    let c = colors();
    let heading = column((
        title(
            move || {
                if s.has_song() {
                    s.title.get()
                } else {
                    s.list_title.get()
                }
            },
            48.0,
        ),
        label(
            move || {
                let error = s.error.get();
                let next = s.next_title.get();
                if !error.is_empty() {
                    error
                } else if !s.has_song() {
                    s.list_status.get()
                } else if next.is_empty() {
                    s.artist.get()
                } else {
                    format!("{}  •  Up next: {next}", s.artist.get())
                }
            },
            16.0,
        )
        .color(move || {
            if s.error.get().is_empty() {
                c.on_surface_variant
            } else {
                c.tertiary
            }
        })
        .elide()
        .fill_width(),
        row((
            pill("play_arrow", "Play", Some((c.primary, c.on_primary)))
                .on_click(cx.act(Controller::play_or_start))
                .visible(move || !s.playing.get()),
            pill("pause", "Pause", Some((c.primary, c.on_primary)))
                .on_click(cx.act(Controller::play_or_start))
                .visible(move || s.playing.get()),
            pill(
                "shuffle",
                "Shuffle",
                Some((c.secondary_container, c.on_secondary_container)),
            )
            .on_click(cx.act(|app| app.shuffle_rows(Source::Songs))),
            pill("sensors", "Start radio", None)
                .on_click(cx.act(Controller::toggle_radio))
                .visible(move || !s.radio.get()),
            pill("sensors", "Stop radio", None)
                .on_click(cx.act(Controller::toggle_radio))
                .visible(move || s.radio.get()),
        ))
        .gap(10.0)
        .padding(insets(6.0, 0.0, 0.0, 0.0)),
    ))
    .gap(6.0)
    .align(Align::Start)
    .padding(insets(0.0, 8.0, 0.0, 8.0))
    .fill_width();

    // Songs, or the albums and artists a search found with them.
    let show_cards = signal(false);
    let has_cards = move || s.cards.with(|cards| !cards.is_empty());
    let tab = move |name: &'static str, cards: bool| {
        button(name)
            .flat()
            .label_family(parts::text_font())
            .label_size(14.0)
            .label_weight(FontWeight::MEDIUM)
            .label_color(move || {
                if show_cards.get() == cards {
                    c.on_surface
                } else {
                    c.on_surface_variant
                }
            })
            .border(1.0, move || {
                if show_cards.get() == cards {
                    c.outline
                } else {
                    Color::TRANSPARENT
                }
            })
            .height(32.0)
            .padding(Insets::symmetric(0.0, 14.0))
            .on_click(move || show_cards.set(cards))
            .visible(has_cards)
    };
    let bar = row((
        // Without a song, the heading above is the list's title.
        label(move || s.list_title.get(), 20.0)
            .weight(FontWeight::SEMIBOLD)
            .elide()
            .grow(1.0)
            .visible(move || s.has_song()),
        tab("Songs", false),
        tab("Albums and artists", true),
    ))
    .gap(4.0)
    .padding(insets(0.0, 16.0, 0.0, 20.0))
    .fill_width()
    .visible(move || s.has_song() || has_cards());
    let body_cx = cx.clone();
    let body = column(keyed(
        move || vec![show_cards.get() && has_cards()],
        |cards| *cards,
        move |cards| {
            if cards.get_untracked() {
                parts::scrolled(column((parts::card_grid(&body_cx, s.cards),)).padding(12.0))
            } else {
                column((songs::song_list(&body_cx, s.songs, Source::Songs),)).fill()
            }
        },
    ))
    .fill();
    column((heading, parts::panel((bar, body)).gap(8.0)))
        .gap(GAP)
        .align(Align::Stretch)
}

/// The queue panel's width: beside the screen, or all of it.
fn queue_width(s: Signals) -> f64 {
    if s.queue_alone() {
        s.content_width()
    } else {
        QUEUE_WIDTH
    }
}

/// Play and Shuffle for a list of songs.
fn play_buttons(cx: &Ctx, source: Source) -> Stack {
    let c = colors();
    row((
        pill("play_arrow", "Play", Some((c.primary, c.on_primary)))
            .on_click(cx.act(move |app| app.play_row(source, 0))),
        pill(
            "shuffle",
            "Shuffle",
            Some((c.secondary_container, c.on_secondary_container)),
        )
        .on_click(cx.act(move |app| app.shuffle_rows(source))),
        grow(),
    ))
    .gap(10.0)
    .fill_width()
}
