//! Settings: account, playback and colours.

use rugkit::prelude::*;
use rugkit::{Button, Children, Stack};

use super::parts::{
    glyph, inset, insets, label, note, pill, scrolled, text_font, title, SCROLL_INSETS,
};
use super::Ctx;
use crate::colors::{colors, hex};
use crate::controller::Controller;
use crate::legal;
use crate::palette::SEEDS;

pub fn settings(cx: &Ctx) -> Stack {
    scrolled(
        column((
            inset(title("Settings", 40.0), insets(0.0, 0.0, 0.0, 8.0)).fill_width(),
            section("Account", account(cx)),
            section("Playback", playback(cx)),
            section("Appearance", appearance(cx)),
            inset(
                note(legal::LEGAL_NOTICE, 12.0).grow(1.0),
                insets(0.0, 8.0, 0.0, 8.0),
            )
            .fill_width(),
            row((
                link("YouTube Terms", legal::YOUTUBE_TERMS_URL),
                link("Google Privacy", legal::GOOGLE_PRIVACY_URL),
            ))
            .gap(8.0),
        ))
        .gap(14.0)
        .padding(SCROLL_INSETS),
    )
}

fn section(name: &str, content: Stack) -> Stack {
    column((
        inset(
            label(name, 18.0).weight(FontWeight::SEMIBOLD),
            insets(0.0, 0.0, 0.0, 8.0),
        ),
        content
            .align(Align::Stretch)
            .padding(20.0)
            .radius(24.0)
            .background(colors().container_low)
            .fill_width(),
    ))
    .gap(8.0)
    .align(Align::Stretch)
    .fill_width()
}

/// A title and hint with `control` at the end.
fn setting(name: &str, hint: &str, control: impl Children + 'static) -> Stack {
    row((
        column((
            label(name, 16.0).weight(FontWeight::MEDIUM),
            note(hint, 13.0).fill_width(),
        ))
        .gap(2.0)
        .align(Align::Start)
        .grow(1.0),
        row(control),
    ))
    .gap(16.0)
    .fill_width()
}

/// A button that opens a web page in the user's browser.
pub fn link(name: &str, url: &'static str) -> Button {
    button(name)
        .flat()
        .label_family(text_font())
        .label_size(13.0)
        .label_color(colors().primary)
        .height(30.0)
        .padding(Insets::symmetric(0.0, 10.0))
        .on_click(move || {
            // Always one of this app's own constant addresses.
            let _ = std::process::Command::new("open").arg(url).spawn();
        })
}

fn account(cx: &Ctx) -> Stack {
    let c = colors();
    let s = cx.s;
    let signed_in = move || s.logged_in.get();
    column((
        row((
            column((
                label(move || s.account.get(), 16.0).weight(FontWeight::MEDIUM),
                note(move || s.account_status.get(), 13.0),
            ))
            .gap(2.0)
            .align(Align::Start)
            .grow(1.0),
            pill("logout", "Sign out", None)
                .on_click(cx.act(Controller::sign_out))
                .visible(signed_in),
        ))
        .gap(16.0)
        .fill_width(),
        row((
            pill(
                "login",
                "Sign in with browser",
                Some((c.primary, c.on_primary)),
            )
            .on_click(cx.act(Controller::sign_in)),
            pill("cookie", "Use a cookie instead", None).on_click(move || s.cookie_open.set(true)),
        ))
        .gap(10.0)
        .visible(move || !signed_in()),
    ))
    .gap(14.0)
}

fn playback(cx: &Ctx) -> Stack {
    let s = cx.s;
    column((
        setting(
            "Resume where you left off",
            "Reopen your last queue and song when the app starts",
            (toggle(s.resume).a11y_label("Resume where you left off"),),
        ),
        setting(
            "Resume at the exact moment",
            "Off: the song starts again from the beginning",
            (toggle(s.resume_position)
                .disabled(move || !s.resume.get())
                .a11y_label("Resume at the exact moment"),),
        )
        .opacity(move || if s.resume.get() { 1.0 } else { 0.4 }),
        setting(
            "Low-performance mode",
            "For older or busy computers: no animations or big cover, the time moves every 5 seconds, and the next song isn't loaded early",
            (toggle(s.low_performance).a11y_label("Low-performance mode"),),
        ),
    ))
    .gap(18.0)
}

fn appearance(cx: &Ctx) -> Stack {
    let c = colors();
    let s = cx.s;
    let mode = |name: &str, id: &'static str| {
        let on = s.appearance.with_untracked(|a| a == id);
        let b = button(name)
            .flat()
            .label_family(text_font())
            .label_size(14.0)
            .label_color(if on {
                c.on_secondary_container
            } else {
                c.on_surface
            })
            .height(36.0)
            .padding(Insets::symmetric(0.0, 16.0))
            .on_click(move || s.appearance.set(id.into()));
        if on {
            b.tint(c.secondary_container)
        } else {
            b.border(1.0, c.outline_variant)
        }
    };
    let swatch = |id: &'static str, color: &str| {
        let on = s.seed.with_untracked(|seed| seed == id);
        let name = id[..1].to_uppercase() + &id[1..];
        button("")
            .flat()
            .tint(hex(color))
            .leading(glyph(if on { "check" } else { "" }, 20.0, Color::WHITE))
            .width(44.0)
            .height(44.0)
            .radius(if on { 14.0 } else { 22.0 })
            .a11y_label(name)
            .on_click(move || s.seed.set(id.into()))
    };
    let swatches: Vec<Button> = SEEDS.iter().map(|(id, color)| swatch(id, color)).collect();
    column((
        setting(
            "Theme",
            "Follow the system, or choose light or dark",
            (row((
                mode("System", "system"),
                mode("Light", "light"),
                mode("Dark", "dark"),
            ))
            .gap(6.0),),
        ),
        setting(
            "Color",
            "Mono is plain black and white; the others tint the whole player",
            (row(swatches).gap(10.0),),
        ),
    ))
    .gap(18.0)
}
