//! The navigation rail.

use rugkit::prelude::*;
use rugkit::{Button, CanvasView, Stack, Transform, Vec2};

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

/// The app icon (`packaging/icon/spinwave.svg`), drawn at the rail's size.
fn logo() -> CanvasView {
    const SIDE: f64 = 52.0;
    /// Distance between the spin's grooves, and their width, on a 240-unit tile.
    const GROOVE: f64 = 19.0;
    // Half circles on the left and right of the middle, one groove apart,
    // join into a spin. Its first two turns are the S.
    let turns = |which: std::ops::Range<u32>| {
        let halves = which.flat_map(|turn| {
            let r = GROOVE * f64::from(2 * turn + 1);
            let half =
                move |y: f64, side: u8| format!("M0 {}a{r} {r} 0 0 {side} 0-{}", y + r, 2.0 * r);
            [half(-GROOVE, 1), half(GROOVE, 0)]
        });
        Path::from_svg_d(&halves.collect::<String>())
    };
    let (spin, s) = (turns(2..5), turns(0..2));
    canvas(move |p, rect| {
        p.fill_rect(rect, 14.0, hex("#0d1330"));
        p.with_clip(rect, 14.0, |p| {
            let scale = rect.width() / 240.0;
            let (sin, cos) = 18f64.to_radians().sin_cos();
            let Point { x, y } = rect.center();
            let unit = Transform {
                coeffs: [cos, sin, -sin, cos, 0.0, 0.0].map(|c| c * scale),
            }
            .then(Transform::translate(Vec2::new(x, y)));
            p.with_transform(unit, |p| {
                p.stroke_path(&spin, GROOVE, hex("#2a4fb5"));
                p.stroke_path(&s, GROOVE, Color::WHITE);
            });
        });
    })
    .width(SIDE)
    .height(SIDE)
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
        logo(),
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
