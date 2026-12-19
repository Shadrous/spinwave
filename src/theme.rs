//! QML `Theme` singleton over the shared colour table (`palette.rs`). QML
//! binds the role props (`Theme.primary`, `Theme.surfaceContainerHigh`, ...)
//! and never does color math; the seed and dark choice live here.

use qtbridge::qobject;

use crate::palette::{palette, SEEDS};

/// QML `Theme` singleton: the seed + dark choice and the resolved roles.
pub struct Theme {
    seed: String,
    appearance: String,
    system_dark: bool,
    dark: bool,
    primary: String,
    on_primary: String,
    primary_container: String,
    on_primary_container: String,
    secondary_container: String,
    on_secondary_container: String,
    tertiary: String,
    tertiary_container: String,
    on_tertiary_container: String,
    surface: String,
    on_surface: String,
    on_surface_variant: String,
    surface_container_low: String,
    surface_container: String,
    surface_container_high: String,
    surface_container_highest: String,
    outline: String,
    outline_variant: String,
    inverse_surface: String,
    inverse_on_surface: String,
    inverse_primary: String,
}

impl Default for Theme {
    fn default() -> Self {
        let mut t = Self {
            seed: "ember".to_string(),
            appearance: if cfg!(target_os = "macos") { "system" } else { "dark" }.to_string(),
            system_dark: true,
            dark: true,
            primary: String::new(),
            on_primary: String::new(),
            primary_container: String::new(),
            on_primary_container: String::new(),
            secondary_container: String::new(),
            on_secondary_container: String::new(),
            tertiary: String::new(),
            tertiary_container: String::new(),
            on_tertiary_container: String::new(),
            surface: String::new(),
            on_surface: String::new(),
            on_surface_variant: String::new(),
            surface_container_low: String::new(),
            surface_container: String::new(),
            surface_container_high: String::new(),
            surface_container_highest: String::new(),
            outline: String::new(),
            outline_variant: String::new(),
            inverse_surface: String::new(),
            inverse_on_surface: String::new(),
            inverse_primary: String::new(),
        };
        if let Some((seed, appearance)) = crate::palette::load() {
            t.seed = seed;
            t.appearance = appearance;
        }
        t.resolve();
        t
    }
}

impl Theme {
    /// Copy the active palette row into the role fields (signal-free).
    fn resolve(&mut self) {
        self.dark = self.appearance == "dark" || (self.appearance == "system" && self.system_dark);
        let row = palette(&self.seed, self.dark);
        self.primary = row[0].to_string();
        self.on_primary = row[1].to_string();
        self.primary_container = row[2].to_string();
        self.on_primary_container = row[3].to_string();
        self.secondary_container = row[4].to_string();
        self.on_secondary_container = row[5].to_string();
        self.tertiary = row[6].to_string();
        self.tertiary_container = row[7].to_string();
        self.on_tertiary_container = row[8].to_string();
        self.surface = row[9].to_string();
        self.on_surface = row[10].to_string();
        self.on_surface_variant = row[11].to_string();
        self.surface_container_low = row[12].to_string();
        self.surface_container = row[13].to_string();
        self.surface_container_high = row[14].to_string();
        self.surface_container_highest = row[15].to_string();
        self.outline = row[16].to_string();
        self.outline_variant = row[17].to_string();
        self.inverse_surface = row[18].to_string();
        self.inverse_on_surface = row[19].to_string();
        self.inverse_primary = row[20].to_string();
    }

    fn refresh(&mut self) {
        self.resolve();
        self.dark_changed();
        self.primary_changed();
        self.on_primary_changed();
        self.primary_container_changed();
        self.on_primary_container_changed();
        self.secondary_container_changed();
        self.on_secondary_container_changed();
        self.tertiary_changed();
        self.tertiary_container_changed();
        self.on_tertiary_container_changed();
        self.surface_changed();
        self.on_surface_changed();
        self.on_surface_variant_changed();
        self.surface_container_low_changed();
        self.surface_container_changed();
        self.surface_container_high_changed();
        self.surface_container_highest_changed();
        self.outline_changed();
        self.outline_variant_changed();
        self.inverse_surface_changed();
        self.inverse_on_surface_changed();
        self.inverse_primary_changed();
    }
}

#[qobject(Singleton, LinkMe, ConvertToCamelCase)]
impl Theme {
    qproperty!("seed", Member = seed, Notify = seed_changed);
    qproperty!("dark", Member = dark, Notify = dark_changed);
    qproperty!("appearance", Member = appearance, Notify = appearance_changed);
    qproperty!("primary", Member = primary, Notify = primary_changed);
    qproperty!("onPrimary", Member = on_primary, Notify = on_primary_changed);
    qproperty!("primaryContainer", Member = primary_container, Notify = primary_container_changed);
    qproperty!("onPrimaryContainer", Member = on_primary_container, Notify = on_primary_container_changed);
    qproperty!("secondaryContainer", Member = secondary_container, Notify = secondary_container_changed);
    qproperty!("onSecondaryContainer", Member = on_secondary_container, Notify = on_secondary_container_changed);
    qproperty!("tertiary", Member = tertiary, Notify = tertiary_changed);
    qproperty!("tertiaryContainer", Member = tertiary_container, Notify = tertiary_container_changed);
    qproperty!("onTertiaryContainer", Member = on_tertiary_container, Notify = on_tertiary_container_changed);
    qproperty!("surface", Member = surface, Notify = surface_changed);
    qproperty!("onSurface", Member = on_surface, Notify = on_surface_changed);
    qproperty!("onSurfaceVariant", Member = on_surface_variant, Notify = on_surface_variant_changed);
    qproperty!("surfaceContainerLow", Member = surface_container_low, Notify = surface_container_low_changed);
    qproperty!("surfaceContainer", Member = surface_container, Notify = surface_container_changed);
    qproperty!("surfaceContainerHigh", Member = surface_container_high, Notify = surface_container_high_changed);
    qproperty!("surfaceContainerHighest", Member = surface_container_highest, Notify = surface_container_highest_changed);
    qproperty!("outline", Member = outline, Notify = outline_changed);
    qproperty!("outlineVariant", Member = outline_variant, Notify = outline_variant_changed);
    qproperty!("inverseSurface", Member = inverse_surface, Notify = inverse_surface_changed);
    qproperty!("inverseOnSurface", Member = inverse_on_surface, Notify = inverse_on_surface_changed);
    qproperty!("inversePrimary", Member = inverse_primary, Notify = inverse_primary_changed);

    #[qsignal]
    fn seed_changed(&mut self);
    #[qsignal]
    fn dark_changed(&mut self);
    #[qsignal]
    fn appearance_changed(&mut self);
    #[qsignal]
    fn primary_changed(&mut self);
    #[qsignal]
    fn on_primary_changed(&mut self);
    #[qsignal]
    fn primary_container_changed(&mut self);
    #[qsignal]
    fn on_primary_container_changed(&mut self);
    #[qsignal]
    fn secondary_container_changed(&mut self);
    #[qsignal]
    fn on_secondary_container_changed(&mut self);
    #[qsignal]
    fn tertiary_changed(&mut self);
    #[qsignal]
    fn tertiary_container_changed(&mut self);
    #[qsignal]
    fn on_tertiary_container_changed(&mut self);
    #[qsignal]
    fn surface_changed(&mut self);
    #[qsignal]
    fn on_surface_changed(&mut self);
    #[qsignal]
    fn on_surface_variant_changed(&mut self);
    #[qsignal]
    fn surface_container_low_changed(&mut self);
    #[qsignal]
    fn surface_container_changed(&mut self);
    #[qsignal]
    fn surface_container_high_changed(&mut self);
    #[qsignal]
    fn surface_container_highest_changed(&mut self);
    #[qsignal]
    fn outline_changed(&mut self);
    #[qsignal]
    fn outline_variant_changed(&mut self);
    #[qsignal]
    fn inverse_surface_changed(&mut self);
    #[qsignal]
    fn inverse_on_surface_changed(&mut self);
    #[qsignal]
    fn inverse_primary_changed(&mut self);

    /// Pick a seed (`mono | ember | ocean | forest | orchid`); unknown ids are ignored.
    #[qslot]
    fn set_seed(&mut self, seed: String) {
        if SEEDS.iter().any(|(id, _)| *id == seed) && seed != self.seed {
            self.seed = seed;
            crate::palette::save(&self.seed, &self.appearance);
            self.refresh();
            self.seed_changed();
        }
    }

    #[qslot]
    fn set_appearance(&mut self, appearance: String) {
        if matches!(appearance.as_str(), "system" | "light" | "dark") && appearance != self.appearance {
            self.appearance = appearance;
            crate::palette::save(&self.seed, &self.appearance);
            self.refresh();
            self.appearance_changed();
        }
    }

    #[qslot]
    fn set_system_dark(&mut self, dark: bool) {
        self.system_dark = dark;
        if self.appearance == "system" && dark != self.dark {
            self.refresh();
        }
    }

    /// Picker swatches as JSON `[{"id","hex"}]`.
    #[qslot]
    fn seeds_json(&self) -> String {
        let rows: Vec<serde_json::Value> = SEEDS
            .iter()
            .map(|(id, hex)| serde_json::json!({ "id": id, "hex": hex }))
            .collect();
        serde_json::to_string(&rows).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_ember_dark() {
        let t = Theme::default();
        assert_eq!((t.seed.as_str(), t.dark), ("ember", true));
        assert_eq!(t.primary, "#ffb68a");
    }
}
