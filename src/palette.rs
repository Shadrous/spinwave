//! The colour table shared by both shells: Material 3 palettes for four seed
//! colours x light/dark, exactly as the approved design (`new_design/`) defines
//! them, plus a neutral `mono` seed (white / near-black, not in the design),
//! and the saved seed + appearance choice.
//!
//! Generated from the design's `THEMES` table.

/// Seeds in picker order: (id, swatch color).
pub const SEEDS: [(&str, &str); 5] = [
    ("mono", "#5e5e5e"),
    ("ember", "#e8710a"),
    ("ocean", "#2f6fe4"),
    ("forest", "#2e8b57"),
    ("orchid", "#9c4dcc"),
];

// One palette row, in field order: primary .. inversePrimary (see `resolve`).
pub type Row = [&'static str; 21];

const MONO_LIGHT: Row = [
    "#1b1b1b", "#ffffff", "#3a3a3a", "#ffffff", "#e3e3e3", "#1b1b1b", "#5e5e5e", "#c6c6c6", "#1b1b1b", "#ffffff", "#1b1b1b", "#474747", "#f7f7f7", "#f1f1f1", "#ebebeb", "#e2e2e2", "#777777", "#c6c6c6", "#303030", "#f1f1f1", "#c6c6c6",
];
const MONO_DARK: Row = [
    "#e2e2e2", "#1b1b1b", "#2a2a2a", "#e2e2e2", "#3a3a3a", "#e2e2e2", "#c6c6c6", "#5e5e5e", "#ffffff", "#000000", "#e2e2e2", "#c6c6c6", "#0e0e0e", "#161616", "#202020", "#2a2a2a", "#919191", "#474747", "#e2e2e2", "#303030", "#5e5e5e",
];
const EMBER_LIGHT: Row = [
    "#994700", "#ffffff", "#e8710a", "#4a1f00", "#feb386", "#78431f", "#0061a3", "#0097f8", "#002d4f", "#fff8f5", "#241913", "#574236", "#fff1ea", "#ffeadf", "#fae4d9", "#f4ded3", "#8b7264", "#dec1b0", "#3b2e26", "#ffede5", "#ffb68a",
];
const EMBER_DARK: Row = [
    "#ffb68a", "#522300", "#e8710a", "#4a1f00", "#6f3c18", "#f1a87b", "#9ecaff", "#0097f8", "#002d4f", "#1b110b", "#f4ded3", "#dec1b0", "#241913", "#291d16", "#342720", "#3f322b", "#a68b7d", "#574236", "#f4ded3", "#3b2e26", "#994700",
];
const OCEAN_LIGHT: Row = [
    "#0055c6", "#ffffff", "#2f6fe4", "#fefbff", "#b8cbff", "#435582", "#974300", "#be5600", "#fffbff", "#faf8ff", "#191b23", "#424654", "#f2f3fd", "#ededf7", "#e7e7f2", "#e1e2ec", "#737785", "#c2c6d6", "#2e3038", "#eff0fa", "#b0c6ff",
];
const OCEAN_DARK: Row = [
    "#b0c6ff", "#002d6f", "#2f6fe4", "#fefbff", "#354874", "#a5b8ea", "#ffb68e", "#be5600", "#fffbff", "#11131a", "#e1e2ec", "#c2c6d6", "#191b23", "#1d1f27", "#272a31", "#32353c", "#8c909f", "#424654", "#e1e2ec", "#2e3038", "#0055c6",
];
const FOREST_LIGHT: Row = [
    "#006a3b", "#ffffff", "#268451", "#f6fff4", "#c6ecce", "#4b6c54", "#973f4c", "#b55764", "#fffbff", "#f6fbf3", "#181d19", "#3f4941", "#f0f5ee", "#ebefe8", "#e5e9e2", "#dfe4dd", "#6f7a70", "#becabe", "#2d322d", "#edf2eb", "#7ed99e",
];
const FOREST_DARK: Row = [
    "#7ed99e", "#00391d", "#47a26b", "#001206", "#2d4e38", "#9abea2", "#ffb2b9", "#d8727f", "#270007", "#101511", "#dfe4dd", "#becabe", "#181d19", "#1c211d", "#262b27", "#313631", "#889489", "#3f4941", "#dfe4dd", "#2d322d", "#006a3b",
];
const ORCHID_LIGHT: Row = [
    "#8131b1", "#ffffff", "#9c4dcc", "#fff5fd", "#ebc3ff", "#6e4d80", "#705d00", "#c5aa40", "#4d3f00", "#fff7fc", "#1f1a21", "#4d4351", "#fcf0fc", "#f6eaf6", "#f0e5f0", "#eadfea", "#7f7383", "#d0c2d3", "#352e37", "#f9edf9", "#e5b4ff",
];
const ORCHID_DARK: Row = [
    "#e5b4ff", "#4f0077", "#9c4dcc", "#fff5fd", "#5c3c6f", "#d1aae5", "#e2c558", "#c5aa40", "#4d3f00", "#171119", "#eadfea", "#d0c2d3", "#1f1a21", "#231e26", "#2e2830", "#39333b", "#998c9d", "#4d4351", "#eadfea", "#352e37", "#8131b1",
];

/// Palette row for `seed` (unknown seeds fall back to ember).
pub fn palette(seed: &str, dark: bool) -> &'static Row {
    match (seed, dark) {
        ("mono", false) => &MONO_LIGHT,
        ("mono", true) => &MONO_DARK,
        ("ember", false) => &EMBER_LIGHT,
        ("ember", true) => &EMBER_DARK,
        ("ocean", false) => &OCEAN_LIGHT,
        ("ocean", true) => &OCEAN_DARK,
        ("forest", false) => &FOREST_LIGHT,
        ("forest", true) => &FOREST_DARK,
        ("orchid", false) => &ORCHID_LIGHT,
        ("orchid", true) => &ORCHID_DARK,
        (_, false) => &EMBER_LIGHT,
        (_, true) => &EMBER_DARK,
    }
}

#[cfg(not(test))]
fn theme_file() -> Option<std::path::PathBuf> {
    Some(crate::paths::config_home()?.join("spinwave").join("theme"))
}

/// The saved choice (seed, appearance) from `~/.config/spinwave/theme`, which
/// holds "<seed> <dark|light|system>".
#[cfg(not(test))]
pub fn load() -> Option<(String, String)> {
    parse_saved(&std::fs::read_to_string(theme_file()?).ok()?)
}

/// Best-effort save of the choice (a theme isn't worth an error).
#[cfg(not(test))]
pub fn save(seed: &str, appearance: &str) {
    if let Some(path) = theme_file() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, format!("{seed} {appearance}\n"));
    }
}

/// Tests keep the default instead of the user's saved choice.
#[cfg(test)]
pub fn load() -> Option<(String, String)> {
    None
}

#[cfg(test)]
pub fn save(_seed: &str, _appearance: &str) {}

/// Parse a saved choice; `None` for anything unexpected (defaults win).
fn parse_saved(text: &str) -> Option<(String, String)> {
    let mut parts = text.split_whitespace();
    let seed = parts.next()?;
    let appearance = parts.next()?;
    (SEEDS.iter().any(|(id, _)| *id == seed) && matches!(appearance, "system" | "light" | "dark"))
        .then(|| (seed.to_string(), appearance.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_palette_row_is_hex() {
        for (seed, _) in SEEDS {
            for dark in [false, true] {
                for hex in palette(seed, dark) {
                    assert!(hex.len() == 7 && hex.starts_with('#'), "{seed} {dark}: {hex}");
                    assert!(hex[1..].chars().all(|c| c.is_ascii_hexdigit()));
                }
            }
        }
        assert_eq!(palette("bogus", false), palette("ember", false));
        assert_ne!(palette("ocean", true), palette("ocean", false));
    }

    #[test]
    fn saved_choice_parses_strictly() {
        assert_eq!(parse_saved("mono light\n"), Some(("mono".to_string(), "light".to_string())));
        assert_eq!(parse_saved("ocean dark"), Some(("ocean".to_string(), "dark".to_string())));
        assert_eq!(parse_saved("ocean system"), Some(("ocean".to_string(), "system".to_string())));
        assert_eq!(parse_saved("bogus dark"), None);
        assert_eq!(parse_saved("ocean"), None);
    }
}
