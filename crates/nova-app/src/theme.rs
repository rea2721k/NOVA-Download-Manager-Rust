use egui::{Color32, CornerRadius, Margin, Stroke, Style, Visuals};

// ABDM-inspired Deep Charcoal-Obsidian Surface System
pub const BG_CANVAS: Color32 = Color32::from_rgb(22, 22, 27);        // #16161B
pub const BG_SIDEBAR: Color32 = Color32::from_rgb(26, 26, 33);       // #1A1A21
pub const BG_CARD: Color32 = Color32::from_rgb(30, 30, 38);          // #1E1E26
pub const BG_CARD_ELEVATED: Color32 = Color32::from_rgb(36, 36, 46); // #24242E
pub const BG_CARD_HOVER: Color32 = Color32::from_rgb(44, 44, 56);    // #2C2C38
pub const BG_INPUT: Color32 = Color32::from_rgb(20, 20, 25);         // #141419
pub const BORDER: Color32 = Color32::from_rgb(46, 46, 58);           // #2E2E3A
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(37, 37, 48);    // #252530

// Signature Cyan -> Indigo -> Violet Gradient & Status Accents
pub const ACCENT_CYAN: Color32 = Color32::from_rgb(86, 204, 242);    // #56CCF2
pub const ACCENT_BLUE: Color32 = Color32::from_rgb(124, 124, 245);   // #7C7CF5
pub const PURPLE: Color32 = Color32::from_rgb(168, 85, 247);         // #A855F7
pub const ACCENT_GLOW: Color32 = Color32::from_rgb(192, 132, 252);   // #C084FC
pub const SUCCESS: Color32 = Color32::from_rgb(34, 197, 94);         // #22C55E
pub const WARNING: Color32 = Color32::from_rgb(234, 179, 8);         // #EAB308
pub const DANGER: Color32 = Color32::from_rgb(239, 68, 68);          // #EF4444

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(234, 234, 240);  // #EAEAF0
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(148, 148, 166);// #9494A6
pub const TEXT_MUTED: Color32 = Color32::from_rgb(100, 100, 118);    // #646476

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
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(124, 124, 245, 42);
    visuals.selection.stroke = Stroke::new(1.0f32, ACCENT_BLUE);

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
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0f32, ACCENT_BLUE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = Color32::from_rgb(48, 48, 64);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0f32, TEXT_PRIMARY);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0f32, PURPLE);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    style.visuals = visuals;
    ctx.set_style(style);
}
