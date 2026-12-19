//! The navigation rail.

use rugkit::prelude::*;
use rugkit::{Button, Stack};

use super::parts::{glyph, grow, insets, label};
use super::Ctx;
use crate::colors::{colors, hex};
use crate::state::{Screen, RAIL_WIDTH};

fn item(cx: &Ctx, icon: &'static str, name: &'static str, screen: Screen) -> Button {
    let c = colors();
    let s = cx.s;
    let active = move || s.screen.get() == screen;
    button("")
        .flat()
        .leading(
            column((
                row((glyph(icon, 24.0, c.on_surface),))
                    .justify(Justify::Center)
                    .width(56.0)
                    .height(32.0)
                    .radius(16.0)
                    .background(move || {
                        if active() {
                            c.secondary_container
                        } else {
                            c.secondary_container.with_alpha(0.0)
                        }
                    }),
                label(name, 12.0).weight(FontWeight::MEDIUM),
            ))
            .gap(4.0),
        )
        .radius(16.0)
        .width(72.0)
        .height(60.0)
        .a11y_label(name)
        .on_click(cx.act(move |app| app.go(screen)))
}

pub fn rail(cx: &Ctx) -> Stack {
    let c = colors();
    let s = cx.s;
    let initial = move || {
        let name = s.account.get();
        match name.chars().next() {
            Some(first) if s.logged_in.get() => first.to_uppercase().to_string(),
            _ => String::new(),
        }
    };
    column((
        row((glyph("graphic_eq", 28.0, Color::WHITE),))
            .justify(Justify::Center)
            .width(52.0)
            .height(52.0)
            .radius(16.0)
            .background(hex("#2f6bf0")),
        grow().height(8.0).grow(0.0),
        item(cx, "home", "Home", Screen::Home),
        item(cx, "library_music", "Library", Screen::Library),
        item(cx, "history", "History", Screen::History),
        item(cx, "settings", "Settings", Screen::Settings),
        grow(),
        button("")
            .flat()
            .tint(c.container_highest)
            .leading(row((
                label(initial, 16.0)
                    .weight(FontWeight::SEMIBOLD)
                    .visible(move || s.logged_in.get()),
                glyph("person", 22.0, c.on_surface_variant).visible(move || !s.logged_in.get()),
            )))
            .width(40.0)
            .height(40.0)
            .a11y_label("Account")
            .on_click(cx.act(|app| app.go(Screen::Settings))),
    ))
    .gap(8.0)
    .padding(insets(0.0, 0.0, 8.0, 0.0))
    .width(RAIL_WIDTH)
}
