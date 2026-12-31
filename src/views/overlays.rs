//! What sits on top of the window: the song menu, messages and dialogs.

use rugkit::prelude::*;
use rugkit::{text_input, Button, Children, Modal, Stack};

use super::parts::{insets, label, note, pill, round_button, title};
use super::settings::link;
use super::Ctx;
use crate::colors::colors;
use crate::controller::Controller;
use crate::legal;
use crate::state::{SignIn, SongMenu, Source};

const MENU_WIDTH: f64 = 220.0;
const MENU_ROW: f64 = 36.0;

/// A one-line message above the player.
pub fn toast(cx: &Ctx) -> Stack {
    let c = colors();
    let s = cx.s;
    column((
        row((label(move || s.toast.get(), 14.0).color(c.inverse_on_surface),))
            .height(44.0)
            .padding(Insets::symmetric(0.0, 22.0))
            .radius(22.0)
            .background(c.inverse_surface)
            .visible(move || s.toast.with(|t| !t.is_empty())),
    ))
    .justify(Justify::End)
    .padding(insets(0.0, 0.0, 140.0, 0.0))
}

fn menu_item(cx: &Ctx, name: impl Into<String>, run: impl Fn(&mut Controller) + 'static) -> Button {
    let name = name.into();
    button("")
        .flat()
        .leading(
            row((label(name.clone(), 14.0).elide().grow(1.0),))
                .padding(Insets::symmetric(0.0, 14.0))
                .grow(1.0),
        )
        .height(MENU_ROW)
        .radius(10.0)
        .fill_width()
        .a11y_label(name)
        .on_click(cx.act(run))
}

/// Menu actions for a song. Each closes the menu, then runs.
fn menu_items(cx: &Ctx, menu: &SongMenu) -> Vec<Button> {
    let s = cx.s;
    let item = |name: &str, run: fn(&mut Controller, &SongMenu)| {
        let menu = menu.clone();
        menu_item(cx, name, move |app| {
            s.menu.set(None);
            run(app, &menu);
        })
    };
    if let Some(playlists) = &menu.playlists {
        return playlists
            .iter()
            .map(|playlist| {
                let (song, playlist) = (menu.song.clone(), playlist.clone());
                menu_item(cx, playlist.title.clone(), move |app| {
                    s.menu.set(None);
                    app.add_to_playlist(&song, &playlist);
                })
            })
            .collect();
    }
    let mut items = Vec::new();
    if menu.source == Source::Queue {
        items.push(item("Play next", |app, m| {
            app.queue_song(&m.song, true);
        }));
        items.push(item("Remove from queue", |app, m| {
            app.unqueue_song(&m.song);
        }));
    } else {
        items.push(item("Play next", |app, m| {
            app.queue_song(&m.song, true);
        }));
        items.push(item("Add to queue", |app, m| {
            app.queue_song(&m.song, false);
        }));
    }
    if s.logged_in.get_untracked() {
        let name = if menu.liked { "Remove like" } else { "Like" };
        items.push(item(name, |app, m| {
            app.toggle_like(&m.song.video_id);
        }));
        items.push(item("Dislike", |app, m| {
            app.dislike(&m.song.video_id);
        }));
        items.push(menu_item(cx, "Add to playlist", |app| {
            app.choose_playlist();
        }));
        if menu.removable {
            items.push(item("Remove from this playlist", |app, m| {
                app.remove_from_playlist(&m.song);
            }));
        }
    }
    items.push(item("Go to artist", |app, m| {
        app.open_artist_of(&m.song);
    }));
    items.push(item("Go to album", |app, m| {
        app.open_album_of(&m.song);
    }));
    items.push(item("Copy link", |app, m| app.copy_link(&m.song)));
    items
}

/// The open song menu, at the pointer. A click elsewhere closes it.
pub fn song_menu(cx: &Ctx) -> Stack {
    let s = cx.s;
    let cx = cx.clone();
    column(keyed(
        move || s.menu.get().into_iter().collect(),
        // A new menu, or the same one now listing playlists, is a new view.
        |menu: &SongMenu| {
            (
                menu.song.video_id.clone(),
                menu.y.to_bits(),
                menu.playlists.is_some(),
            )
        },
        move |menu| {
            let c = colors();
            let menu = menu.get_untracked();
            let window = s.window.get_untracked();
            let items = menu_items(&cx, &menu);
            let content = items.len() as f64 * MENU_ROW;
            let height = content.min(window.height - 80.0);
            let x = menu.x.min(window.width - MENU_WIDTH - 24.0).max(8.0);
            let y = menu.y.min(window.height - height - 24.0).max(8.0);
            let card = column((scroll(column(items).align(Align::Stretch).fill_width())
                .fill_width()
                .height(height),))
            .width(MENU_WIDTH)
            .padding(6.0)
            .radius(16.0)
            .background(c.container_highest)
            .elevation(10.0);
            zstack((
                canvas(|_, _| {})
                    .on_pointer_down(move |_, _| s.menu.set(None))
                    .width(move || s.window.get().width)
                    .height(move || s.window.get().height),
                column((card,))
                    .align(Align::Start)
                    .padding(insets(y, 0.0, 0.0, x)),
            ))
        },
    ))
    .align(Align::Start)
}

// ---- Dialogs --------------------------------------------------------------------------------

fn dialog(open: Signal<bool>, name: &'static str, body: impl Children + 'static) -> Modal<Stack> {
    modal(
        open,
        column((
            row((
                title(name, 24.0).grow(1.0),
                round_button("close", "Close", 36.0, None, colors().on_surface)
                    .on_click(move || open.set(false)),
            ))
            .fill_width(),
            column(body).gap(14.0).align(Align::Start).fill_width(),
        ))
        .gap(12.0)
        .align(Align::Start)
        .width(420.0),
    )
    .a11y_label(name)
}

fn sign_in_status(cx: &Ctx) -> Stack {
    let c = colors();
    let s = cx.s;
    row((note(
        move || match s.sign_in.get() {
            SignIn::Idle => String::new(),
            SignIn::Waiting => "Waiting for you to sign in in the new window…".into(),
            SignIn::Finishing => "Checking your account…".into(),
            SignIn::Failed(message) => message,
        },
        14.0,
    )
    .color(move || match s.sign_in.get() {
        SignIn::Failed(_) => c.tertiary,
        _ => c.on_surface_variant,
    })
    .width(420.0),))
    .visible(move || s.sign_in.get() != SignIn::Idle)
}

/// Where the session is kept.
const KEYRING: &str = if cfg!(target_os = "macos") {
    "your Mac's keychain"
} else if cfg!(windows) {
    "Windows Credential Manager"
} else {
    "your system keyring"
};

pub fn sign_in_dialog(cx: &Ctx) -> Modal<Stack> {
    let c = colors();
    let s = cx.s;
    dialog(
        s.sign_in_open,
        "Sign in to YouTube Music",
        (
            note(
                format!(
                    "A separate sign-in window opens. Your password never reaches this app; the \
                     session is kept in {KEYRING}."
                ),
                14.0,
            )
            .width(420.0),
            sign_in_status(cx),
            row((
                pill("login", "Open it again", Some((c.primary, c.on_primary)))
                    .on_click(cx.act(Controller::sign_in))
                    .visible(move || matches!(s.sign_in.get(), SignIn::Failed(_))),
                pill("cookie", "Use a cookie", None).on_click(move || {
                    s.sign_in_open.set(false);
                    s.cookie_open.set(true);
                }),
            ))
            .gap(10.0),
        ),
    )
}

pub fn cookie_dialog(cx: &Ctx) -> Modal<Stack> {
    let c = colors();
    let header = signal(String::new());
    dialog(
        cx.s.cookie_open,
        "Sign in with a cookie",
        (
            note(
                format!(
                    "In a browser signed in at music.youtube.com, open the developer tools, pick \
                     any request to music.youtube.com and copy its Cookie header. It goes only to \
                     {KEYRING} and YouTube Music."
                ),
                14.0,
            )
            .width(420.0),
            text_input(header)
                .placeholder("Cookie header")
                .size(14.0)
                .width(420.0),
            sign_in_status(cx),
            pill("login", "Sign in", Some((c.primary, c.on_primary)))
                .disabled(move || header.with(|h| h.trim().is_empty()))
                .on_click(cx.act(move |app| {
                    let text = header.get_untracked();
                    // Don't keep the secret in the field.
                    header.set(String::new());
                    app.sign_in_with_cookie(text);
                })),
        ),
    )
}

pub fn upgrade_dialog(cx: &Ctx) -> Modal<Stack> {
    dialog(
        cx.s.upgrade_open,
        "YouTube Music Premium",
        (
            note(legal::upgrade_message(), 14.0).width(420.0),
            row((
                link("Open YouTube Music", legal::YTMUSIC_URL),
                link("YouTube Terms", legal::YOUTUBE_TERMS_URL),
            ))
            .gap(8.0),
        ),
    )
}
