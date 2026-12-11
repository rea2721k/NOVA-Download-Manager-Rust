use crate::theme;
use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
use nova_core::{SegmentInfo, SegmentState};

#[derive(Debug, Clone, Copy)]
pub enum NavIcon {
    All,
    Active,
    Completed,
    Paused,
    Failed,
    Archive,
    Program,
    Video,
    Document,
}

#[derive(Debug, Clone, Copy)]
pub enum ToolbarIcon {
    AddUrl,
    Resume,
    ResumeAll,
    Pause,
    Stop,
    Delete,
    PauseAll,
    ClearDone,
    Batch,
    Collector,
    Extension,
    Settings,
}

pub fn draw_nova_logo(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let rad = (size * 0.28) as u8;

    // Outer ambient glow
    p.circle_filled(
        c,
        size * 0.56,
        Color32::from_rgba_unmultiplied(6, 182, 212, 24),
    );
    p.circle_filled(
        c,
        size * 0.44,
        Color32::from_rgba_unmultiplied(37, 99, 235, 32),
    );

    // Sleek dark-navy badge body
    p.rect_filled(rect, CornerRadius::same(rad), Color32::from_rgb(13, 21, 39));
    p.rect_stroke(
        rect,
        CornerRadius::same(rad),
        Stroke::new(1.6f32, theme::ACCENT_CYAN),
        StrokeKind::Inside,
    );

    // Inner orbital ring
    p.circle_stroke(
        c,
        size * 0.36,
        Stroke::new(1.2f32, Color32::from_rgba_unmultiplied(56, 189, 248, 120)),
    );

    // Geometric NOVA double-chevron & core stem
    let s = size * 0.23;
    let sw = (size * 0.08).max(2.2);

    // Vertical energy core
    p.line_segment(
        [Pos2::new(c.x, c.y - s * 1.05), Pos2::new(c.x, c.y + s * 0.48)],
        Stroke::new(sw, Color32::WHITE),
    );

    // Primary downward arrow wings
    p.line_segment(
        [Pos2::new(c.x - s * 0.78, c.y - s * 0.08), Pos2::new(c.x, c.y + s * 0.65)],
        Stroke::new(sw, theme::ACCENT_GLOW),
    );
    p.line_segment(
        [Pos2::new(c.x + s * 0.78, c.y - s * 0.08), Pos2::new(c.x, c.y + s * 0.65)],
        Stroke::new(sw, theme::ACCENT_GLOW),
    );

    // Upper speed chevron accent
    p.line_segment(
        [Pos2::new(c.x - s * 0.46, c.y - s * 0.68), Pos2::new(c.x, c.y - s * 0.26)],
        Stroke::new((sw * 0.75).max(1.5), theme::ACCENT_CYAN),
    );
    p.line_segment(
        [Pos2::new(c.x + s * 0.46, c.y - s * 0.68), Pos2::new(c.x, c.y - s * 0.26)],
        Stroke::new((sw * 0.75).max(1.5), theme::ACCENT_CYAN),
    );

    // Base dock bar
    p.line_segment(
        [Pos2::new(c.x - s * 0.85, c.y + s * 1.04), Pos2::new(c.x + s * 0.85, c.y + s * 1.04)],
        Stroke::new((sw * 0.85).max(2.0), theme::ACCENT_CYAN),
    );

    // Top-right nova star spark
    p.circle_filled(
        Pos2::new(c.x + size * 0.27, c.y - size * 0.27),
        (size * 0.055).max(1.8),
        theme::ACCENT_GLOW,
    );
}

pub fn toolbar_button(
    ui: &mut Ui,
    icon: ToolbarIcon,
    label: &str,
    accent: Color32,
    enabled: bool,
    primary: bool,
) -> egui::Response {
    let desired = Vec2::new(74.0, 58.0);
    let (rect, resp) = ui.allocate_exact_size(
        desired,
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let hover_t = ui.ctx().animate_bool_responsive(resp.id, enabled && resp.hovered());
    let pressed = enabled && resp.is_pointer_button_down_on();
    let p = ui.painter();

    let draw_rect = if pressed { rect.translate(Vec2::new(0.0, 1.0)) } else { rect };

    let bg = if !enabled {
        Color32::TRANSPARENT
    } else if primary {
        if pressed {
            Color32::from_rgb(29, 78, 216)
        } else if resp.hovered() {
            Color32::from_rgb(59, 130, 246)
        } else {
            Color32::from_rgb(37, 99, 235)
        }
    } else if pressed {
        Color32::from_rgb(30, 44, 72)
    } else {
        let alpha = (hover_t * 225.0) as u8;
        Color32::from_rgba_unmultiplied(26, 38, 62, alpha)
    };

    let border = if !enabled {
        Stroke::NONE
    } else if primary {
        Stroke::new(1.0f32, theme::ACCENT_GLOW)
    } else if hover_t > 0.05 {
        Stroke::new(
            1.0f32,
            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), (hover_t * 185.0) as u8),
        )
    } else {
        Stroke::NONE
    };

    p.rect_filled(draw_rect, CornerRadius::same(10), bg);
    if border != Stroke::NONE {
        p.rect_stroke(draw_rect, CornerRadius::same(10), border, StrokeKind::Inside);
    }

    if enabled && !primary && hover_t > 0.15 {
        let bar_w = 24.0 * hover_t;
        let bar_rect = Rect::from_center_size(
            Pos2::new(draw_rect.center().x, draw_rect.max.y - 2.0),
            Vec2::new(bar_w, 2.5),
        );
        p.rect_filled(bar_rect, CornerRadius::same(2), accent);
    }

    let icon_col = if !enabled {
        Color32::from_rgba_unmultiplied(100, 116, 139, 120)
    } else if primary {
        Color32::WHITE
    } else {
        accent
    };
    let text_col = if !enabled {
        Color32::from_rgba_unmultiplied(100, 116, 139, 135)
    } else if primary {
        Color32::WHITE
    } else {
        theme::TEXT_PRIMARY
    };

    let ic = Pos2::new(draw_rect.center().x, draw_rect.min.y + 21.0);
    draw_toolbar_icon(p, ic, icon, icon_col);

    p.text(
        Pos2::new(draw_rect.center().x, draw_rect.max.y - 13.0),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(11.0),
        text_col,
    );

    resp
}

pub fn toggle_switch(ui: &mut Ui, value: &mut bool, title: &str, subtitle: &str) -> egui::Response {
    let mut changed = false;
    let resp = ui
        .horizontal(|ui| {
            let switch_size = Vec2::new(42.0, 22.0);
            let (rect, sw_resp) = ui.allocate_exact_size(switch_size, Sense::click());
            if sw_resp.clicked() {
                *value = !*value;
                changed = true;
            }
            let anim = ui.ctx().animate_bool_responsive(sw_resp.id, *value);
            let p = ui.painter();

            let track_col = Color32::from_rgb(
                (30.0 + anim * (6.0 - 30.0)) as u8,
                (41.0 + anim * (182.0 - 41.0)) as u8,
                (59.0 + anim * (212.0 - 59.0)) as u8,
            );
            p.rect_filled(rect, CornerRadius::same(11), track_col);
            p.rect_stroke(
                rect,
                CornerRadius::same(11),
                Stroke::new(
                    1.0f32,
                    if *value { theme::ACCENT_GLOW } else { theme::BORDER },
                ),
                StrokeKind::Inside,
            );

            let knob_x = rect.min.x + 11.0 + anim * (rect.width() - 22.0);
            p.circle_filled(
                Pos2::new(knob_x, rect.center().y),
                7.5,
                Color32::WHITE,
            );

            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(title).size(13.0).strong().color(theme::TEXT_PRIMARY));
                if !subtitle.is_empty() {
                    ui.label(RichText::new(subtitle).size(11.0).color(theme::TEXT_SECONDARY));
                }
            });
            sw_resp
        })
        .inner;
    let _ = changed;
    resp
}

pub fn quick_action_card(
    ui: &mut Ui,
    title: &str,
    desc: &str,
    icon: ToolbarIcon,
    accent: Color32,
) -> egui::Response {
    let desired = Vec2::new(225.0, 112.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let hover_t = ui.ctx().animate_bool_responsive(resp.id, resp.hovered());
    let pressed = resp.is_pointer_button_down_on();
    let draw_rect = if pressed { rect.translate(Vec2::new(0.0, 1.5)) } else { rect };
    let p = ui.painter();

    let bg = if pressed {
        Color32::from_rgb(26, 37, 60)
    } else if resp.hovered() {
        theme::BG_CARD_ELEVATED
    } else {
        theme::BG_CARD
    };
    let border_alpha = 70 + (hover_t * 155.0) as u8;
    let border = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), border_alpha);

    p.rect_filled(draw_rect, CornerRadius::same(12), bg);
    p.rect_stroke(draw_rect, CornerRadius::same(12), Stroke::new(1.0f32, border), StrokeKind::Inside);

    let badge_rect = Rect::from_min_size(
        Pos2::new(draw_rect.min.x + 14.0, draw_rect.min.y + 14.0),
        Vec2::splat(32.0),
    );
    p.rect_filled(
        badge_rect,
        CornerRadius::same(9),
        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 34),
    );
    draw_toolbar_icon(p, badge_rect.center(), icon, accent);

    p.text(
        Pos2::new(draw_rect.max.x - 16.0, draw_rect.min.y + 28.0),
        egui::Align2::RIGHT_CENTER,
        "->",
        egui::FontId::proportional(13.0),
        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), (110.0 + hover_t * 145.0) as u8),
    );

    p.text(
        Pos2::new(draw_rect.min.x + 14.0, draw_rect.min.y + 62.0),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(13.5),
        theme::TEXT_PRIMARY,
    );
    p.text(
        Pos2::new(draw_rect.min.x + 14.0, draw_rect.min.y + 84.0),
        egui::Align2::LEFT_CENTER,
        desc,
        egui::FontId::proportional(11.0),
        theme::TEXT_SECONDARY,
    );

    resp
}

fn draw_toolbar_icon(p: &egui::Painter, c: Pos2, icon: ToolbarIcon, col: Color32) {
    let st = Stroke::new(1.8f32, col);
    match icon {
        ToolbarIcon::AddUrl => {
            p.circle_stroke(c, 9.5, st);
            p.line_segment([Pos2::new(c.x - 4.5, c.y), Pos2::new(c.x + 4.5, c.y)], st);
            p.line_segment([Pos2::new(c.x, c.y - 4.5), Pos2::new(c.x, c.y + 4.5)], st);
        }
        ToolbarIcon::Resume => {
            p.circle_stroke(c, 9.5, st);
            let pts = vec![
                Pos2::new(c.x - 3.0, c.y - 4.5),
                Pos2::new(c.x + 5.0, c.y),
                Pos2::new(c.x - 3.0, c.y + 4.5),
            ];
            p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
        }
        ToolbarIcon::ResumeAll => {
            let pts1 = vec![
                Pos2::new(c.x - 7.5, c.y - 5.0),
                Pos2::new(c.x - 0.5, c.y),
                Pos2::new(c.x - 7.5, c.y + 5.0),
            ];
            let pts2 = vec![
                Pos2::new(c.x + 0.5, c.y - 5.0),
                Pos2::new(c.x + 7.5, c.y),
                Pos2::new(c.x + 0.5, c.y + 5.0),
            ];
            p.add(egui::Shape::convex_polygon(pts1, col, Stroke::NONE));
            p.add(egui::Shape::convex_polygon(pts2, col, Stroke::NONE));
        }
        ToolbarIcon::Pause => {
            p.circle_stroke(c, 9.5, st);
            p.line_segment([Pos2::new(c.x - 3.0, c.y - 4.0), Pos2::new(c.x - 3.0, c.y + 4.0)], Stroke::new(2.2f32, col));
            p.line_segment([Pos2::new(c.x + 3.0, c.y - 4.0), Pos2::new(c.x + 3.0, c.y + 4.0)], Stroke::new(2.2f32, col));
        }
        ToolbarIcon::Stop => {
            p.circle_stroke(c, 9.5, st);
            p.rect_filled(Rect::from_center_size(c, Vec2::splat(7.5)), CornerRadius::same(1), col);
        }
        ToolbarIcon::Delete => {
            let r = Rect::from_center_size(Pos2::new(c.x, c.y + 1.5), Vec2::new(11.0, 12.0));
            p.rect_stroke(r, CornerRadius::same(2), st, StrokeKind::Inside);
            p.line_segment([Pos2::new(c.x - 7.5, c.y - 5.5), Pos2::new(c.x + 7.5, c.y - 5.5)], st);
            p.line_segment([Pos2::new(c.x - 3.0, c.y - 8.0), Pos2::new(c.x + 3.0, c.y - 8.0)], st);
        }
        ToolbarIcon::PauseAll => {
            p.rect_stroke(Rect::from_center_size(c, Vec2::splat(17.0)), CornerRadius::same(4), st, StrokeKind::Inside);
            p.rect_filled(Rect::from_center_size(c, Vec2::splat(7.0)), CornerRadius::same(1), col);
        }
        ToolbarIcon::ClearDone => {
            p.line_segment([Pos2::new(c.x - 7.0, c.y - 4.0), Pos2::new(c.x + 7.0, c.y - 4.0)], st);
            p.line_segment([Pos2::new(c.x - 5.0, c.y + 1.0), Pos2::new(c.x + 5.0, c.y + 1.0)], st);
            p.line_segment([Pos2::new(c.x - 2.0, c.y + 6.0), Pos2::new(c.x + 6.0, c.y + 6.0)], st);
        }
        ToolbarIcon::Batch => {
            p.rect_stroke(Rect::from_center_size(c, Vec2::new(15.0, 14.0)), CornerRadius::same(3), st, StrokeKind::Inside);
            p.line_segment([Pos2::new(c.x - 4.0, c.y - 2.5), Pos2::new(c.x + 4.0, c.y - 2.5)], st);
            p.line_segment([Pos2::new(c.x - 4.0, c.y + 2.5), Pos2::new(c.x + 4.0, c.y + 2.5)], st);
        }
        ToolbarIcon::Collector => {
            p.circle_stroke(Pos2::new(c.x - 2.0, c.y - 2.0), 6.2, st);
            p.line_segment([Pos2::new(c.x + 2.8, c.y + 2.8), Pos2::new(c.x + 8.5, c.y + 8.5)], Stroke::new(2.2f32, col));
        }
        ToolbarIcon::Extension => {
            p.rect_stroke(Rect::from_center_size(c, Vec2::splat(15.0)), CornerRadius::same(4), st, StrokeKind::Inside);
            p.circle_filled(c, 3.0, col);
        }
        ToolbarIcon::Settings => {
            p.circle_stroke(c, 7.2, st);
            p.circle_filled(c, 2.6, col);
        }
    }
}

pub fn draw_nav_icon(ui: &mut Ui, icon: NavIcon, color: Color32) {
    let size = 14.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let st = Stroke::new(1.4f32, color);

    match icon {
        NavIcon::All => {
            p.rect_stroke(rect.shrink(2.0), CornerRadius::same(3), st, StrokeKind::Inside);
            p.line_segment([Pos2::new(c.x - 2.5, c.y - 1.5), Pos2::new(c.x + 2.5, c.y - 1.5)], st);
            p.line_segment([Pos2::new(c.x - 2.5, c.y + 1.5), Pos2::new(c.x + 2.5, c.y + 1.5)], st);
        }
        NavIcon::Active => {
            p.line_segment([Pos2::new(c.x, c.y - 4.5), Pos2::new(c.x, c.y + 3.0)], st);
            p.line_segment([Pos2::new(c.x - 3.0, c.y), Pos2::new(c.x, c.y + 3.5)], st);
            p.line_segment([Pos2::new(c.x + 3.0, c.y), Pos2::new(c.x, c.y + 3.5)], st);
        }
        NavIcon::Completed => {
            p.circle_stroke(c, 5.2, st);
            p.line_segment([Pos2::new(c.x - 2.4, c.y), Pos2::new(c.x - 0.5, c.y + 2.0)], st);
            p.line_segment([Pos2::new(c.x - 0.5, c.y + 2.0), Pos2::new(c.x + 2.8, c.y - 2.0)], st);
        }
        NavIcon::Paused => {
            p.line_segment([Pos2::new(c.x - 2.2, c.y - 3.8), Pos2::new(c.x - 2.2, c.y + 3.8)], st);
            p.line_segment([Pos2::new(c.x + 2.2, c.y - 3.8), Pos2::new(c.x + 2.2, c.y + 3.8)], st);
        }
        NavIcon::Failed => {
            p.circle_stroke(c, 5.2, st);
            p.line_segment([Pos2::new(c.x - 2.0, c.y - 2.0), Pos2::new(c.x + 2.0, c.y + 2.0)], st);
            p.line_segment([Pos2::new(c.x + 2.0, c.y - 2.0), Pos2::new(c.x - 2.0, c.y + 2.0)], st);
        }
        NavIcon::Archive => {
            p.rect_stroke(rect.shrink(2.2), CornerRadius::same(2), st, StrokeKind::Inside);
            p.line_segment([Pos2::new(rect.min.x + 2.2, c.y - 1.0), Pos2::new(rect.max.x - 2.2, c.y - 1.0)], st);
        }
        NavIcon::Program => {
            p.rect_stroke(rect.shrink(2.0), CornerRadius::same(2), st, StrokeKind::Inside);
            p.line_segment([Pos2::new(c.x - 2.5, c.y - 1.0), Pos2::new(c.x - 0.5, c.y + 1.0)], st);
            p.line_segment([Pos2::new(c.x - 0.5, c.y + 1.0), Pos2::new(c.x - 2.5, c.y + 3.0)], st);
        }
        NavIcon::Video => {
            p.rect_stroke(rect.shrink(2.0), CornerRadius::same(2), st, StrokeKind::Inside);
            p.line_segment([Pos2::new(c.x - 1.5, c.y - 2.5), Pos2::new(c.x + 2.5, c.y)], st);
            p.line_segment([Pos2::new(c.x + 2.5, c.y), Pos2::new(c.x - 1.5, c.y + 2.5)], st);
        }
        NavIcon::Document => {
            let r = Rect::from_center_size(c, Vec2::new(8.5, 10.5));
            p.rect_stroke(r, CornerRadius::same(1), st, StrokeKind::Inside);
            p.line_segment([Pos2::new(c.x - 2.2, c.y - 1.5), Pos2::new(c.x + 2.2, c.y - 1.5)], st);
            p.line_segment([Pos2::new(c.x - 2.2, c.y + 1.5), Pos2::new(c.x + 2.2, c.y + 1.5)], st);
        }
    }
}

pub fn draw_progress_bar(ui: &mut Ui, progress: f32, height: f32, color: Color32) {
    let width = ui.available_width().max(60.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let p = ui.painter();

    p.rect_filled(rect, CornerRadius::same((height / 2.0) as u8), theme::BG_INPUT);
    let fill_w = (rect.width() * progress.clamp(0.0, 1.0)).max(if progress > 0.0 { height } else { 0.0 });
    if fill_w > 0.0 {
        let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_w, height));
        p.rect_filled(fill_rect, CornerRadius::same((height / 2.0) as u8), color);
    }
}

pub fn draw_mini_segments(ui: &mut Ui, segments: &[SegmentInfo]) {
    if segments.is_empty() {
        return;
    }
    let width = ui.available_width().max(80.0);
    let height = 9.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let p = ui.painter();

    let n = segments.len() as f32;
    let gap = 2.0;
    let seg_w = ((rect.width() - gap * (n - 1.0)) / n).max(3.0);

    for (i, seg) in segments.iter().enumerate() {
        let x = rect.min.x + (i as f32) * (seg_w + gap);
        let seg_rect = Rect::from_min_size(Pos2::new(x, rect.min.y), Vec2::new(seg_w, height));
        p.rect_filled(seg_rect, CornerRadius::same(2), theme::BG_INPUT);

        let prog = seg.progress();
        if prog > 0.0 {
            let color = match seg.state {
                SegmentState::Completed => theme::SUCCESS,
                SegmentState::Active => theme::ACCENT_CYAN,
                SegmentState::Failed => theme::DANGER,
                SegmentState::Pending => theme::TEXT_MUTED,
            };
            let fill = Rect::from_min_size(seg_rect.min, Vec2::new((seg_w * prog).max(2.0), height));
            p.rect_filled(fill, CornerRadius::same(2), color);
        }
    }
}

pub fn draw_sparkline(ui: &mut Ui, samples: &[f64], height: f32) {
    let width = ui.available_width().max(120.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let p = ui.painter();

    p.rect_filled(rect, CornerRadius::same(8), theme::BG_INPUT);
    p.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0f32, theme::BORDER),
        StrokeKind::Inside,
    );

    if samples.len() < 2 {
        return;
    }

    let max_val = samples.iter().copied().fold(1024.0f64, f64::max);
    let inner = rect.shrink(6.0);
    let step_x = inner.width() / (samples.len() - 1) as f32;

    let mut pts = Vec::with_capacity(samples.len());
    for (i, &v) in samples.iter().enumerate() {
        let x = inner.min.x + i as f32 * step_x;
        let norm = (v / max_val).clamp(0.0, 1.0) as f32;
        let y = inner.max.y - norm * inner.height();
        pts.push(Pos2::new(x, y));
    }

    for win in pts.windows(2) {
        p.line_segment([win[0], win[1]], Stroke::new(2.0f32, theme::ACCENT_CYAN));
    }
}

pub fn primary_button(ui: &mut Ui, label: &str) -> egui::Response {
    let btn = egui::Button::new(RichText::new(label).strong().color(Color32::WHITE))
        .fill(theme::ACCENT_BLUE)
        .stroke(Stroke::new(1.0f32, theme::ACCENT_CYAN))
        .corner_radius(CornerRadius::same(8));
    ui.add(btn)
}

pub fn danger_button(ui: &mut Ui, label: &str) -> egui::Response {
    let btn = egui::Button::new(RichText::new(label).strong().color(Color32::WHITE))
        .fill(Color32::from_rgb(185, 28, 28))
        .stroke(Stroke::new(1.0f32, theme::DANGER))
        .corner_radius(CornerRadius::same(8));
    ui.add(btn)
}
