//! Building blocks the screens share.

use std::path::PathBuf;
use std::rc::Rc;

use rugkit::images::{load_image, ImageRequest};
use rugkit::prelude::*;
use rugkit::{register_font_file, Button, CanvasView, Children, IntoProp, Stack, Text};

use super::Ctx;
use crate::colors::{colors, Colors};
use crate::state::{Card, CardKind, Signals};
use crate::{art, models};

const TEXT_FONT: &str = "Roboto";
const TITLE_FONT: &str = "Google Sans Flex";
const ICON_FONT: &str = "Material Symbols Rounded";

/// Load the bundled fonts: from this app's bundle or folder, then
/// `$SPINWAVE_FONTS`, then the installed app.
pub fn load_fonts() {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            dirs.extend([dir.join("../Resources/fonts"), dir.join("fonts")]);
        }
    }
    dirs.extend(std::env::var_os("SPINWAVE_FONTS").map(PathBuf::from));
    dirs.push("/Applications/Spinwave.app/Contents/Resources/fonts".into());
    for file in [
        "Roboto.ttf",
        "GoogleSansFlex.ttf",
        "MaterialSymbolsRounded.ttf",
    ] {
        match dirs.iter().map(|dir| dir.join(file)).find(|p| p.is_file()) {
            Some(path) => {
                if let Err(e) = register_font_file(&path) {
                    eprintln!("{}: {e}", path.display());
                }
            }
            None => eprintln!("{file} not found; using the system face"),
        }
    }
}

pub fn text_font() -> FontFamily {
    FontFamily::Named(TEXT_FONT.into())
}

fn icon_font() -> FontFamily {
    FontFamily::Named(ICON_FONT.into())
}

/// Body text in the main text colour.
pub fn label(content: impl IntoProp<String>, size: f32) -> Text {
    text(content)
        .size(size)
        .family(text_font())
        .color(colors().on_surface)
}

/// Secondary text.
pub fn note(content: impl IntoProp<String>, size: f32) -> Text {
    label(content, size).color(colors().on_surface_variant)
}

/// A screen's one-line title.
pub fn title(content: impl IntoProp<String>, size: f32) -> Text {
    text(content)
        .size(size)
        .weight(FontWeight::BOLD)
        .family(FontFamily::Named(TITLE_FONT.into()))
        .color(colors().on_surface)
        .elide()
        .fill_width()
}

/// An icon from Material Symbols, by ligature name.
pub fn glyph(name: impl IntoProp<String>, size: f32, color: impl IntoProp<Color>) -> Text {
    text(name).size(size).family(icon_font()).color(color)
}

/// Text styles for painted rows.
pub fn painted(size: f32, color: Color) -> TextStyle {
    TextStyle::new(size).family(text_font()).color(color)
}

pub fn painted_glyph(size: f32, color: Color) -> TextStyle {
    TextStyle::new(size).family(icon_font()).color(color)
}

pub const fn insets(top: f64, right: f64, bottom: f64, left: f64) -> Insets {
    Insets {
        top,
        right,
        bottom,
        left,
    }
}

/// Around a scrolling screen's content; the right side leaves room for the
/// scroll bar.
pub const SCROLL_INSETS: Insets = insets(0.0, 14.0, 12.0, 0.0);

/// `text` with space around it (text ignores its own padding).
pub fn inset(text: Text, around: Insets) -> Stack {
    row((text,)).padding(around)
}

/// Empty space that takes what's left.
pub fn grow() -> Stack {
    column(()).grow(1.0)
}

/// Take the parent's width and its remaining height.
pub trait Fill {
    fn fill(self) -> Self;
}

impl Fill for Stack {
    fn fill(self) -> Self {
        // Height 0 plus grow: the content can't push the parent taller.
        self.align(Align::Stretch)
            .fill_width()
            .height(0.0)
            .grow(1.0)
    }
}

/// `content` in a scroll view that fills its parent.
pub fn scrolled(content: Stack) -> Stack {
    column((scroll(content.align(Align::Stretch).fill_width())
        .fill_width()
        .height(0.0)
        .grow(1.0),))
    .fill()
}

/// A rounded card that fills its parent, for a list.
pub fn panel(content: impl Children + 'static) -> Stack {
    column(content)
        .padding(insets(12.0, 0.0, 0.0, 0.0))
        .radius(28.0)
        .background(colors().container_low)
        .clip()
        .fill()
}

/// A large button with an icon: filled with `(background, text)` colours, or
/// outlined.
pub fn pill(icon: impl IntoProp<String>, title: &str, fill: Option<(Color, Color)>) -> Button {
    let c = colors();
    let fg = fill.map_or(c.on_surface, |(_, fg)| fg);
    let b = button(title)
        .flat()
        .a11y_label(title) // or it's read as the icon's name
        .leading(glyph(icon, 20.0, fg))
        .label_family(text_font())
        .label_size(15.0)
        .label_weight(FontWeight::MEDIUM)
        .label_color(fg)
        .height(42.0)
        .padding(Insets::symmetric(0.0, 20.0));
    match fill {
        Some((bg, _)) => b.tint(bg),
        None => b.border(1.0, c.outline),
    }
}

/// A round icon button.
pub fn round_button(
    icon: impl IntoProp<String>,
    a11y: &str,
    size: f64,
    bg: Option<Color>,
    fg: impl IntoProp<Color>,
) -> Button {
    let b = button("")
        .flat()
        .leading(glyph(icon, (size * 0.5) as f32, fg))
        .width(size)
        .height(size)
        .a11y_label(a11y);
    match bg {
        Some(bg) => b.tint(bg),
        None => b,
    }
}

/// The picture at `url`, downloaded and decoded in the background.
pub fn paint_art(p: &mut Painter<'_>, rect: Rect, radius: f64, url: &str, empty: Color) {
    let scale = p.scale();
    let px = |side: f64| (side * scale).ceil() as u32;
    let picture = art::path_for(url).and_then(|path| {
        let request = ImageRequest::file(path)
            .size(px(rect.width()), px(rect.height()))
            .fit(ImageFit::Cover);
        load_image(&request).ready().cloned()
    });
    match picture {
        Some(picture) => p.draw_image_fit(rect, radius, &picture, ImageFit::Cover),
        None => p.fill_rect(rect, radius, empty),
    }
}

/// A square picture.
pub fn artwork(
    s: Signals,
    url: impl Fn() -> String + 'static,
    side: f64,
    radius: f64,
) -> CanvasView {
    let empty = colors().container_highest;
    canvas(move |p, rect| {
        let _ = s.art_version.get();
        let url = url();
        let url = if side > 100.0 {
            models::hires_thumbnail_url(&url)
        } else {
            models::small_thumbnail_url(&url)
        };
        paint_art(p, rect, radius, &url, empty);
    })
    .width(side)
    .height(side)
}

/// A tile that opens a playlist, album or artist.
fn card_tile(cx: &Ctx, card: &Card, c: Colors) -> Button {
    let art = card.art.clone();
    let radius = if card.kind == CardKind::Artist {
        28.0
    } else {
        12.0
    };
    let open = card.clone();
    button("")
        .flat()
        .tint(c.container_high)
        .leading(
            row((
                artwork(cx.s, move || art.clone(), 56.0, radius),
                column((
                    label(card.title.clone(), 15.0)
                        .weight(FontWeight::MEDIUM)
                        .elide()
                        .fill_width(),
                    note(card.subtitle.clone(), 13.0).elide().fill_width(),
                ))
                .gap(2.0)
                .align(Align::Start)
                .grow(1.0),
            ))
            .gap(12.0)
            .padding(insets(8.0, 14.0, 8.0, 8.0))
            .grow(1.0),
        )
        .radius(20.0)
        .height(72.0)
        .fill_width()
        .a11y_label(card.title.clone())
        .on_click(cx.act(move |app| app.open_card(&open)))
}

/// Cards in as many equal columns as fit the current screen.
pub fn card_grid(cx: &Ctx, cards: Signal<Rc<Vec<Card>>>) -> Stack {
    let s = cx.s;
    let cx = cx.clone();
    let columns = move || ((s.screen_width() / 250.0).floor().max(1.0)) as u16;
    column(keyed(
        move || vec![columns()],
        |columns| *columns,
        move |columns| {
            let cx = cx.clone();
            grid(
                columns.get_untracked(),
                keyed(
                    move || cards.get().to_vec(),
                    |card| (card.kind, card.id.clone()),
                    move |card| card_tile(&cx, &card.get_untracked(), colors()),
                ),
            )
            .gap(8.0)
            .fill_width()
        },
    ))
    .align(Align::Stretch)
    .fill_width()
}
