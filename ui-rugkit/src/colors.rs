//! The active colours, from the table both shells share (`../src/palette.rs`).
//!
//! Views read [`colors`] while they're built; when the choice changes the app
//! calls [`apply`] and rebuilds the view, so nothing has to track colours.

use std::cell::Cell;

use rugkit::{set_theme, theme, Color, Spring, Theme};

use crate::palette::{palette, Row};

macro_rules! roles {
    ($($name:ident = $index:literal),+ $(,)?) => {
        /// Material 3 colour roles, named as in the design.
        #[derive(Clone, Copy)]
        pub struct Colors { $(pub $name: Color),+ }

        impl Colors {
            fn from_row(row: &Row) -> Self {
                Self { $($name: hex(row[$index])),+ }
            }
        }
    };
}

// The positions are the palette table's columns; unused roles are left out.
roles! {
    primary = 0,
    on_primary = 1,
    secondary_container = 4,
    on_secondary_container = 5,
    tertiary = 6,
    surface = 9,
    on_surface = 10,
    on_surface_variant = 11,
    container_low = 12,
    container_high = 14,
    container_highest = 15,
    outline = 16,
    outline_variant = 17,
    inverse_surface = 18,
    inverse_on_surface = 19,
}

/// `#rrggbb` (a test checks every entry of the shared table).
pub fn hex(text: &str) -> Color {
    Color::from_hex(u32::from_str_radix(text.trim_start_matches('#'), 16).unwrap_or(0))
}

thread_local! {
    static ACTIVE: Cell<Colors> = Cell::new(Colors::from_row(palette("ocean", true)));
}

pub fn colors() -> Colors {
    ACTIVE.get()
}

/// Switch to `seed` in light or dark, including rugkit's own widgets.
pub fn apply(seed: &str, dark: bool) {
    let c = Colors::from_row(palette(seed, dark));
    ACTIVE.set(c);
    set_theme(Theme {
        background: c.surface,
        surface: c.container_low,
        surface_raised: c.container_high,
        ink: c.on_surface,
        ink_soft: c.on_surface_variant,
        accent: c.primary,
        border: c.outline_variant,
        layout_spring: Spring::SNAPPY,
        ..theme()
    });
}
