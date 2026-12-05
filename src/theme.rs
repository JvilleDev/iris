//! Sistema de diseño «Sala de control» (ver DESIGN.md). Único lugar con literales de color.

use eframe::egui::{self, epaint::Shadow, Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle};

/// Colores.
pub mod c {
    use super::Color32;
    pub const BASE: Color32 = Color32::from_rgb(0x0B, 0x0D, 0x10);
    pub const PANEL: Color32 = Color32::from_rgb(0x12, 0x15, 0x1A);
    pub const RAISED: Color32 = Color32::from_rgb(0x1A, 0x1E, 0x25);
    pub const OVERLAY: Color32 = Color32::from_rgb(0x23, 0x28, 0x31);
    pub const ACTIVE: Color32 = Color32::from_rgb(0x2D, 0x33, 0x3E);
    pub const SCRIM: Color32 = Color32::from_rgba_premultiplied(8, 9, 11, 184);

    pub const B_SUBTLE: Color32 = Color32::from_rgb(0x23, 0x28, 0x31);
    pub const B_DEFAULT: Color32 = Color32::from_rgb(0x32, 0x39, 0x45);
    pub const B_STRONG: Color32 = Color32::from_rgb(0x4A, 0x53, 0x61);

    pub const TEXT: Color32 = Color32::from_rgb(0xE8, 0xEC, 0xF1);
    pub const TEXT2: Color32 = Color32::from_rgb(0xA3, 0xAD, 0xBB);
    pub const TEXT3: Color32 = Color32::from_rgb(0x6B, 0x74, 0x82);
    pub const ON_ACCENT: Color32 = Color32::from_rgb(0x06, 0x13, 0x1A);

    pub const ACCENT: Color32 = Color32::from_rgb(0x4F, 0xC3, 0xF7);
    pub const ACCENT_H: Color32 = Color32::from_rgb(0x7D, 0xD3, 0xF9);
    pub const ACCENT_P: Color32 = Color32::from_rgb(0x2F, 0xA9, 0xE0);
    pub const LIVE: Color32 = Color32::from_rgb(0x3F, 0xD6, 0x8A);
    /// Celdas apagadas del logo (assets/logo/propuesta-a-mosaico.svg).
    pub const LOGO_CELL: Color32 = Color32::from_rgb(0x3A, 0x42, 0x50);
    pub const CONNECTING: Color32 = Color32::from_rgb(0xF5, 0xB8, 0x3D);
    pub const ERROR: Color32 = Color32::from_rgb(0xFF, 0x6B, 0x6B);
    pub const ERROR_SOLID: Color32 = Color32::from_rgb(0xC9, 0x35, 0x3A);
    pub const ERROR_SOLID_H: Color32 = Color32::from_rgb(0xD9, 0x44, 0x4A);
    pub const ERROR_SOLID_P: Color32 = Color32::from_rgb(0xB0, 0x2E, 0x33);
    pub const WARNING: Color32 = Color32::from_rgb(0xFF, 0x9F, 0x45);
    pub const DETECT: Color32 = Color32::from_rgb(0xFF, 0x5C, 0xD6);
    pub const NVR: Color32 = Color32::from_rgb(0xB7, 0x9C, 0xFF);

    pub const PLATE: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 158);
    pub const PLATE_S: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 204);
    pub const WHITE: Color32 = Color32::WHITE;

    /// Semántico con transparencia (tinte de chip/selección).
    pub fn tint(c: Color32, alpha_pct: u8) -> Color32 {
        Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (alpha_pct as u16 * 255 / 100) as u8)
    }
}

/// Radios.
pub mod r {
    use super::CornerRadius;
    pub const XS: CornerRadius = CornerRadius::same(3);
    pub const SM: CornerRadius = CornerRadius::same(4);
    pub const MD: CornerRadius = CornerRadius::same(6);
    pub const LG: CornerRadius = CornerRadius::same(10);
    pub const XL: CornerRadius = CornerRadius::same(14);
}

pub fn font_title() -> FontId {
    FontId::new(16.0, FontFamily::Name("plex-semibold".into()))
}
pub fn font_display() -> FontId {
    FontId::new(20.0, FontFamily::Name("plex-semibold".into()))
}
pub fn font_body() -> FontId {
    FontId::new(13.0, FontFamily::Proportional)
}
pub fn font_strong() -> FontId {
    FontId::new(13.0, FontFamily::Name("plex-medium".into()))
}
pub fn font_small() -> FontId {
    FontId::new(12.0, FontFamily::Proportional)
}
pub fn font_overline() -> FontId {
    FontId::new(11.0, FontFamily::Name("plex-semibold".into()))
}
pub fn font_video() -> FontId {
    FontId::new(12.0, FontFamily::Name("plex-medium".into()))
}
pub fn font_mono() -> FontId {
    FontId::new(12.0, FontFamily::Monospace)
}
pub fn font_mono_small() -> FontId {
    FontId::new(11.0, FontFamily::Name("plex-mono-medium".into()))
}

/// Carga IBM Plex (Sans/Mono) si los TTF están en `fonts/` junto al ejecutable, en `assets/fonts/`
/// o en el directorio de datos; si no, las familias nombradas usan las fuentes por defecto de egui.
fn load_fonts(ctx: &egui::Context) {
    let mut defs = egui::FontDefinitions::default();
    let dirs: Vec<std::path::PathBuf> = [
        std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("fonts"))),
        Some(std::path::PathBuf::from("assets/fonts")),
        Some(crate::store::data_dir().join("fonts")),
    ]
    .into_iter()
    .flatten()
    .collect();
    let find = |file: &str| dirs.iter().find_map(|d| std::fs::read(d.join(file)).ok());
    let wanted = [
        ("plex", "IBMPlexSans-Regular.ttf", FontFamily::Proportional),
        ("plex-medium", "IBMPlexSans-Medium.ttf", FontFamily::Name("plex-medium".into())),
        ("plex-semibold", "IBMPlexSans-SemiBold.ttf", FontFamily::Name("plex-semibold".into())),
        ("plex-mono", "IBMPlexMono-Regular.ttf", FontFamily::Monospace),
        ("plex-mono-medium", "IBMPlexMono-Medium.ttf", FontFamily::Name("plex-mono-medium".into())),
    ];
    // Las familias nombradas siempre existen (respaldo: fuentes por defecto).
    for name in ["plex-medium", "plex-semibold"] {
        defs.families.insert(FontFamily::Name(name.into()), defs.families[&FontFamily::Proportional].clone());
    }
    defs.families.insert(FontFamily::Name("plex-mono-medium".into()), defs.families[&FontFamily::Monospace].clone());
    for (key, file, family) in wanted {
        if let Some(bytes) = find(file) {
            defs.font_data.insert(key.into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            defs.families.entry(family).or_default().insert(0, key.into());
        }
    }
    ctx.set_fonts(defs);
}

/// Instala fuentes, estilos y visuales. Llamar una vez al crear la app.
pub fn install(ctx: &egui::Context) {
    load_fonts(ctx);
    ctx.set_theme(egui::ThemePreference::Dark);
    // shortcut: 0,5 s es el intervalo por defecto de macOS (egui trae 0,3 y un doble clic
    // normal cuenta como dos sueltos). Si hace falta el del usuario: NSEvent.doubleClickInterval.
    ctx.options_mut(|o| o.input_options.max_double_click_delay = 0.5);
    ctx.global_style_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, font_display()),
            (TextStyle::Body, font_body()),
            (TextStyle::Button, font_strong()),
            (TextStyle::Small, font_small()),
            (TextStyle::Monospace, font_mono()),
        ]
        .into();
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 5.0);
        style.spacing.interact_size = egui::vec2(28.0, 28.0);
        style.spacing.indent = 20.0;
        // Sin rebote elástico al pasarse del final: con trackpad, egui retiene el hueco en blanco
        // mientras cree que los dedos siguen puestos y tarda mucho en volver.
        style.spacing.scroll.kinetic.rubber_band = false;
        style.spacing.window_margin = egui::Margin::same(24);
        style.spacing.menu_margin = egui::Margin::same(4);
        style.animation_time = 0.12;
        style.interaction.tooltip_delay = 0.5;

        let v = &mut style.visuals;
        v.dark_mode = true;
        v.panel_fill = c::PANEL;
        v.window_fill = c::OVERLAY;
        v.extreme_bg_color = c::RAISED;
        v.faint_bg_color = Color32::from_rgb(0x15, 0x19, 0x20);
        v.code_bg_color = c::ACTIVE;
        v.window_stroke = Stroke::new(1.0, c::B_DEFAULT);
        v.window_corner_radius = r::XL;
        v.menu_corner_radius = r::LG;
        v.window_shadow = Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(140) };
        v.popup_shadow = Shadow { offset: [0, 2], blur: 8, spread: 0, color: Color32::from_black_alpha(102) };
        v.selection.bg_fill = c::tint(c::ACCENT, 35);
        v.selection.stroke = Stroke::new(1.0, c::ACCENT);
        v.hyperlink_color = c::ACCENT;
        v.warn_fg_color = c::WARNING;
        v.error_fg_color = c::ERROR;
        v.text_cursor.stroke = Stroke::new(2.0, c::ACCENT);

        v.widgets.noninteractive.bg_fill = c::PANEL;
        v.widgets.noninteractive.weak_bg_fill = c::PANEL;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, c::B_SUBTLE);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, c::TEXT2);
        v.widgets.noninteractive.corner_radius = r::MD;
        for (w, fill, stroke) in [
            (&mut v.widgets.inactive, c::RAISED, c::B_DEFAULT),
            (&mut v.widgets.hovered, c::OVERLAY, c::B_STRONG),
            (&mut v.widgets.active, c::ACTIVE, c::B_STRONG),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0, stroke);
            w.fg_stroke = Stroke::new(1.0, c::TEXT);
            w.corner_radius = r::MD;
            w.expansion = 0.0;
        }
        v.widgets.open.bg_fill = c::OVERLAY;
        v.widgets.open.weak_bg_fill = c::OVERLAY;
        v.widgets.open.bg_stroke = Stroke::new(1.0, c::ACCENT);
        v.widgets.open.corner_radius = r::MD;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(c: Color32) -> f64 {
        let f = |v: u8| {
            let v = v as f64 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
    }
    fn ratio(a: Color32, b: Color32) -> f64 {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// Los tokens informativos cumplen AA (4.5:1) sobre todas las superficies.
    #[test]
    fn informative_colors_meet_aa() {
        for bg in [c::BASE, c::PANEL, c::RAISED, c::OVERLAY] {
            for fg in [c::TEXT, c::TEXT2, c::ACCENT, c::LIVE, c::CONNECTING, c::ERROR, c::WARNING, c::DETECT, c::NVR] {
                assert!(ratio(fg, bg) >= 4.5, "{fg:?} sobre {bg:?} = {}", ratio(fg, bg));
            }
        }
        assert!(ratio(c::ON_ACCENT, c::ACCENT) >= 7.0);
        assert!(ratio(c::WHITE, c::ERROR_SOLID) >= 4.5);
    }
}
