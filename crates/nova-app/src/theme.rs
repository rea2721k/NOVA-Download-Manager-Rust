use egui::{Color32, CornerRadius, Margin, Stroke, Style, Visuals};

pub const BG_CANVAS: Color32 = Color32::from_rgb(11, 15, 25);
pub const BG_SIDEBAR: Color32 = Color32::from_rgb(15, 21, 36);
pub const BG_CARD: Color32 = Color32::from_rgb(20, 28, 47);
pub const BG_CARD_ELEVATED: Color32 = Color32::from_rgb(26, 36, 59);
pub const BG_CARD_HOVER: Color32 = Color32::from_rgb(33, 46, 75);
pub const BG_INPUT: Color32 = Color32::from_rgb(9, 13, 22);
pub const BORDER: Color32 = Color32::from_rgb(42, 58, 92);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(28, 40, 66);

pub const ACCENT_BLUE: Color32 = Color32::from_rgb(59, 130, 246);
pub const ACCENT_CYAN: Color32 = Color32::from_rgb(0, 229, 255);
pub const ACCENT_GLOW: Color32 = Color32::from_rgb(94, 234, 212);
pub const SUCCESS: Color32 = Color32::from_rgb(16, 217, 155);
pub const WARNING: Color32 = Color32::from_rgb(245, 158, 11);
pub const DANGER: Color32 = Color32::from_rgb(239, 68, 68);
pub const PURPLE: Color32 = Color32::from_rgb(139, 92, 246);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(243, 246, 252);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(152, 166, 188);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(100, 116, 139);

pub fn install_windows_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut loaded_segoe = false;

    for path in [
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\seguisb.ttf",
    ] {
        if let Ok(data) = std::fs::read(path) {
            fonts.font_data.insert(
                "segoe_ui".to_owned(),
                std::sync::Arc::new(egui::FontData::from_owned(data)),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "segoe_ui".to_owned());
            loaded_segoe = true;
            break;
        }
    }

    if loaded_segoe {
        if let Ok(data) = std::fs::read(r"C:\Windows\Fonts\consola.ttf") {
            fonts.font_data.insert(
                "consolas".to_owned(),
                std::sync::Arc::new(egui::FontData::from_owned(data)),
            );
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .insert(0, "consolas".to_owned());
        }
        ctx.set_fonts(fonts);
    }
}

pub fn apply_nova_theme(ctx: &egui::Context) {
    install_windows_fonts(ctx);

    let mut style: Style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 7.0);
    style.spacing.window_margin = Margin::same(16);

    let mut visuals = Visuals::dark();
    visuals.dark_mode = true;
    visuals.panel_fill = BG_CANVAS;
    visuals.window_fill = BG_SIDEBAR;
    visuals.window_stroke = Stroke::new(1.0f32, BORDER);
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.extreme_bg_color = BG_INPUT;
    visuals.faint_bg_color = BG_CARD;
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(6, 182, 212, 48);
    visuals.selection.stroke = Stroke::new(1.0f32, ACCENT_CYAN);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0f32, TEXT_PRIMARY);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = BG_CARD_ELEVATED;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0f32, TEXT_PRIMARY);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0f32, BORDER);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = BG_CARD_HOVER;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0f32, TEXT_PRIMARY);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0f32, ACCENT_CYAN);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = Color32::from_rgb(33, 49, 78);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0f32, TEXT_PRIMARY);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0f32, ACCENT_GLOW);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    style.visuals = visuals;
    ctx.set_style(style);
}
