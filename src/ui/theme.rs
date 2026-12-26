//! Visual theme tokens, perceptual chart palettes, and `egui` style configuration.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Stroke, Style, Visuals};

#[derive(Clone, Debug)]
pub struct Theme {
    pub dark_mode: bool,
    pub bg_canvas: Color32,
    pub bg_panel: Color32,
    pub bg_card: Color32,
    pub bg_card_hover: Color32,
    pub bg_elevated: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_soft: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub free_space: Color32,
    pub hidden_space: Color32,
    pub aggregate_tile: Color32,
    ring_palette: [(u8, u8, u8); 10],
}

impl Theme {
    pub fn slate_dark() -> Self {
        Self {
            dark_mode: true,
            bg_canvas: Color32::from_rgb(17, 20, 25),
            bg_panel: Color32::from_rgb(23, 27, 34),
            bg_card: Color32::from_rgb(30, 35, 44),
            bg_card_hover: Color32::from_rgb(39, 46, 58),
            bg_elevated: Color32::from_rgb(35, 41, 52),
            border: Color32::from_rgb(48, 55, 68),
            border_strong: Color32::from_rgb(72, 82, 100),
            text_primary: Color32::from_rgb(237, 240, 245),
            text_secondary: Color32::from_rgb(172, 181, 196),
            text_muted: Color32::from_rgb(118, 128, 145),
            accent: Color32::from_rgb(228, 155, 58),
            accent_hover: Color32::from_rgb(242, 173, 78),
            accent_soft: Color32::from_rgba_unmultiplied(228, 155, 58, 38),
            success: Color32::from_rgb(72, 187, 130),
            warning: Color32::from_rgb(234, 170, 64),
            danger: Color32::from_rgb(224, 92, 88),
            free_space: Color32::from_rgb(36, 42, 52),
            hidden_space: Color32::from_rgb(78, 86, 102),
            aggregate_tile: Color32::from_rgb(92, 101, 118),
            ring_palette: [
                (224, 142, 69),  // Warm Amber
                (212, 101, 86),  // Terracotta
                (67, 158, 146),  // Sea Teal
                (79, 134, 198),  // Workshop Blue
                (136, 171, 92),  // Olive Sage
                (198, 120, 148), // Muted Rose
                (94, 158, 189),  // Slate Cyan
                (219, 171, 75),  // Ochre Gold
                (133, 122, 196), // Iris Slate
                (181, 118, 84),  // Copper
            ],
        }
    }

    pub fn warm_light() -> Self {
        Self {
            dark_mode: false,
            bg_canvas: Color32::from_rgb(245, 243, 238),
            bg_panel: Color32::from_rgb(252, 251, 248),
            bg_card: Color32::from_rgb(238, 235, 228),
            bg_card_hover: Color32::from_rgb(229, 225, 216),
            bg_elevated: Color32::from_rgb(255, 255, 255),
            border: Color32::from_rgb(214, 209, 198),
            border_strong: Color32::from_rgb(180, 174, 162),
            text_primary: Color32::from_rgb(28, 31, 36),
            text_secondary: Color32::from_rgb(84, 90, 100),
            text_muted: Color32::from_rgb(132, 138, 148),
            accent: Color32::from_rgb(196, 114, 26),
            accent_hover: Color32::from_rgb(214, 128, 36),
            accent_soft: Color32::from_rgba_unmultiplied(196, 114, 26, 30),
            success: Color32::from_rgb(38, 148, 94),
            warning: Color32::from_rgb(198, 126, 22),
            danger: Color32::from_rgb(198, 62, 58),
            free_space: Color32::from_rgb(226, 223, 215),
            hidden_space: Color32::from_rgb(168, 172, 180),
            aggregate_tile: Color32::from_rgb(154, 159, 168),
            ring_palette: [
                (214, 128, 52),
                (198, 88, 74),
                (52, 144, 132),
                (64, 118, 182),
                (118, 154, 74),
                (182, 102, 130),
                (76, 140, 172),
                (202, 152, 56),
                (116, 104, 178),
                (164, 102, 70),
            ],
        }
    }

    pub fn apply_to_ctx(&self, ctx: &egui::Context) {
        let mut style = Style {
            visuals: if self.dark_mode {
                Visuals::dark()
            } else {
                Visuals::light()
            },
            ..Style::default()
        };

        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.window_margin = egui::Margin::same(14);

        style.visuals.panel_fill = self.bg_canvas;
        style.visuals.window_fill = self.bg_elevated;
        style.visuals.extreme_bg_color = self.bg_panel;
        style.visuals.faint_bg_color = self.bg_card;
        style.visuals.override_text_color = Some(self.text_primary);
        style.visuals.window_stroke = Stroke::new(1.0_f32, self.border);
        style.visuals.window_corner_radius = CornerRadius::same(10);

        style.visuals.widgets.noninteractive.bg_fill = self.bg_card;
        style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, self.border);
        style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, self.text_secondary);
        style.visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

        style.visuals.widgets.inactive.bg_fill = self.bg_card;
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, self.border);
        style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, self.text_primary);
        style.visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

        style.visuals.widgets.hovered.bg_fill = self.bg_card_hover;
        style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, self.border_strong);
        style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, self.text_primary);
        style.visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

        style.visuals.widgets.active.bg_fill = self.accent;
        style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, self.accent_hover);
        style.visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        style.visuals.widgets.active.corner_radius = CornerRadius::same(6);

        style.visuals.selection.bg_fill = self.accent_soft;
        style.visuals.selection.stroke = Stroke::new(1.0_f32, self.accent);

        ctx.set_style(style);
    }

    /// Computes a smoothly interpolated categorical color along `[0.0, 1.0)` shaded by depth & file/folder role.
    pub fn chart_color(&self, position_frac: f32, depth: usize, is_file: bool) -> Color32 {
        let n = self.ring_palette.len();
        let scaled = position_frac.rem_euclid(1.0) * n as f32;
        let idx0 = (scaled.floor() as usize) % n;
        let idx1 = (idx0 + 1) % n;
        let t = scaled.fract();

        let c0 = self.ring_palette[idx0];
        let c1 = self.ring_palette[idx1];
        let base = Color32::from_rgb(
            lerp_u8(c0.0, c1.0, t),
            lerp_u8(c0.1, c1.1, t),
            lerp_u8(c0.2, c1.2, t),
        );

        let depth_fade = ((depth.saturating_sub(1)) as f32 * 0.11).clamp(0.0, 0.42);
        let target = if self.dark_mode {
            Color32::from_rgb(205, 212, 224)
        } else {
            Color32::from_rgb(245, 243, 238)
        };
        let mut shaded = blend(base, target, depth_fade);
        if is_file {
            shaded = blend(shaded, self.bg_card, 0.28);
        }
        shaded
    }
}

#[inline]
fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t).round().clamp(0.0, 255.0) as u8
}

#[inline]
pub fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(
        lerp_u8(a.r(), b.r(), t),
        lerp_u8(a.g(), b.g(), t),
        lerp_u8(a.b(), b.b(), t),
        lerp_u8(a.a(), b.a(), t),
    )
}

#[inline]
pub fn lighten(c: Color32, amount: f32) -> Color32 {
    blend(c, Color32::WHITE, amount)
}

#[inline]
pub fn with_alpha(c: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

#[inline]
pub fn font_regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

#[inline]
pub fn font_mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}
