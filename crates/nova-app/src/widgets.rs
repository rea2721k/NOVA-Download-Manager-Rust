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
    let r = size * 0.45;

    // 3D Crystal Prism Hexagon fallback (when texture isn't passed)
    let mut outer = Vec::with_capacity(6);
    for i in 0..6 {
        let ang = (-90.0_f32 + i as f32 * 60.0).to_radians();
        outer.push(Pos2::new(c.x + r * ang.cos(), c.y + r * ang.sin()));
    }
    p.add(egui::Shape::convex_polygon(
        outer.clone(),
        Color32::from_rgb(26, 26, 38),
        Stroke::new(1.5f32, theme::ACCENT_CYAN),
    ));
    let u = size * 0.24;
    let sw = (size * 0.085).max(2.0);
    p.line_segment([Pos2::new(c.x - u * 0.65, c.y - u * 0.72), Pos2::new(c.x - u * 0.65, c.y + u * 0.72)], Stroke::new(sw, theme::TEXT_PRIMARY));
    p.line_segment([Pos2::new(c.x - u * 0.65, c.y - u * 0.70), Pos2::new(c.x + u * 0.65, c.y + u * 0.70)], Stroke::new(sw, theme::ACCENT_CYAN));
    p.line_segment([Pos2::new(c.x + u * 0.65, c.y - u * 0.72), Pos2::new(c.x + u * 0.65, c.y + u * 0.72)], Stroke::new(sw, theme::PURPLE));
}

pub fn draw_nova_logo_tex(ui: &mut Ui, tex: Option<&egui::TextureHandle>, size: f32) {
    if let Some(t) = tex {
        ui.add(egui::Image::new(egui::load::SizedTexture::new(t.id(), Vec2::splat(size))));
    } else {
        draw_nova_logo(ui, size);
    }
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t) as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t) as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t) as u8,
        (a.a() as f32 + (b.a() as f32 - a.a() as f32) * t) as u8,
    )
}

pub fn gradient_accent(t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        lerp_color(theme::ACCENT_CYAN, theme::ACCENT_BLUE, t * 2.0)
    } else {
        lerp_color(theme::ACCENT_BLUE, theme::PURPLE, (t - 0.5) * 2.0)
    }
}

/// Signature ABDM Cyan -> Violet gradient progress bar on recessed #141419 track
pub fn draw_gradient_progress_bar_in_rect(p: &egui::Painter, rect: Rect, progress: f32, paused_or_err: Option<Color32>) {
    let rad = (rect.height() / 2.0).round().max(3.0) as u8;
    p.rect_filled(rect, CornerRadius::same(rad), theme::BG_INPUT);
    p.rect_stroke(rect, CornerRadius::same(rad), Stroke::new(1.0f32, theme::BORDER_SUBTLE), StrokeKind::Inside);

    let prog = progress.clamp(0.0, 1.0);
    if prog <= 0.0 {
        return;
    }
    let fill_w = (rect.width() * prog).max(rect.height());
    let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_w.min(rect.width()), rect.height()));

    if let Some(solid) = paused_or_err {
        p.rect_filled(fill_rect, CornerRadius::same(rad), solid);
        return;
    }

    // Smooth segmented horizontal mesh approximation for crisp Cyan -> Violet gradient
    let steps = 18usize;
    let step_w = fill_rect.width() / steps as f32;
    for i in 0..steps {
        let t = (i as f32 + 0.5) / steps as f32 * prog.max(0.25);
        let col = gradient_accent(t);
        let x0 = fill_rect.min.x + i as f32 * step_w;
        let seg = Rect::from_min_max(
            Pos2::new(x0, fill_rect.min.y),
            Pos2::new((x0 + step_w + 0.6).min(fill_rect.max.x), fill_rect.max.y),
        );
        let cr = if i == 0 && i + 1 == steps {
            CornerRadius::same(rad)
        } else if i == 0 {
            CornerRadius { nw: rad, sw: rad, ne: 0, se: 0 }
        } else if i + 1 == steps {
            CornerRadius { nw: 0, sw: 0, ne: rad, se: rad }
        } else {
            CornerRadius::ZERO
        };
        p.rect_filled(seg, cr, col);
    }
}

pub fn draw_progress_bar(ui: &mut Ui, progress: f32, height: f32, override_col: Option<Color32>) {
    let width = ui.available_width().max(60.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    draw_gradient_progress_bar_in_rect(ui.painter(), rect, progress, override_col);
}

/// Signature ABDM dark button with Cyan -> Purple gradient outline
pub fn gradient_outline_button(ui: &mut Ui, label: &str, min_size: Vec2) -> egui::Response {
    let text_galley = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(12.5),
        theme::TEXT_PRIMARY,
    );
    let target_size = Vec2::new(min_size.x.max(text_galley.size().x + 28.0), min_size.y);
    let (rect, resp) = ui
        .allocate_exact_size(target_size, Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let pressed = resp.is_pointer_button_down_on();
    let p = ui.painter();

    let fill = if pressed {
        Color32::from_rgb(38, 36, 58)
    } else if hovered {
        Color32::from_rgb(34, 34, 48)
    } else {
        Color32::from_rgb(26, 26, 36)
    };
    p.rect_filled(rect, CornerRadius::same(8), fill);

    // Draw gradient border segments cleanly around the rounded rect
    let steps = 16usize;
    let sw = if hovered { 1.6f32 } else { 1.35f32 };
    for i in 0..steps {
        let t0 = i as f32 / steps as f32;
        let t1 = (i + 1) as f32 / steps as f32;
        let col = gradient_accent((t0 + t1) * 0.5);
        let x0 = rect.min.x + 6.0 + (rect.width() - 12.0) * t0;
        let x1 = rect.min.x + 6.0 + (rect.width() - 12.0) * t1;
        p.line_segment([Pos2::new(x0, rect.min.y + 0.5), Pos2::new(x1, rect.min.y + 0.5)], Stroke::new(sw, col));
        p.line_segment([Pos2::new(x0, rect.max.y - 0.5), Pos2::new(x1, rect.max.y - 0.5)], Stroke::new(sw, col));
    }
    p.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(sw, Color32::from_rgba_unmultiplied(124, 124, 245, 165)),
        StrokeKind::Inside,
    );

    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(12.5),
        theme::TEXT_PRIMARY,
    );
    resp
}

pub fn toolbar_button(
    ui: &mut Ui,
    icon: ToolbarIcon,
    label: &str,
    accent: Color32,
    enabled: bool,
    primary: bool,
) -> egui::Response {
    let desired = Vec2::new(72.0, 54.0);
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
            Color32::from_rgb(38, 36, 56)
        } else if resp.hovered() {
            Color32::from_rgb(34, 34, 48)
        } else {
            Color32::from_rgb(28, 28, 38)
        }
    } else if pressed {
        theme::BG_CARD_ELEVATED
    } else {
        let alpha = (hover_t * 235.0) as u8;
        Color32::from_rgba_unmultiplied(36, 36, 46, alpha)
    };

    let border = if !enabled {
        Stroke::NONE
    } else if primary {
        Stroke::new(1.3f32, theme::ACCENT_BLUE)
    } else if hover_t > 0.05 {
        Stroke::new(
            1.0f32,
            Color32::from_rgba_unmultiplied(theme::BORDER.r(), theme::BORDER.g(), theme::BORDER.b(), (hover_t * 255.0) as u8),
        )
    } else {
        Stroke::NONE
    };

    p.rect_filled(draw_rect, CornerRadius::same(8), bg);
    if border != Stroke::NONE {
        p.rect_stroke(draw_rect, CornerRadius::same(8), border, StrokeKind::Inside);
    }

    if primary && enabled {
        let bar_rect = Rect::from_center_size(
            Pos2::new(draw_rect.center().x, draw_rect.max.y - 1.5),
            Vec2::new(34.0, 2.0),
        );
        p.rect_filled(bar_rect, CornerRadius::same(1), theme::ACCENT_CYAN);
    }

    let icon_col = if !enabled {
        Color32::from_rgba_unmultiplied(100, 100, 118, 120)
    } else if primary {
        theme::ACCENT_CYAN
    } else {
        lerp_color(theme::TEXT_SECONDARY, accent, hover_t * 0.85)
    };
    let text_col = if !enabled {
        Color32::from_rgba_unmultiplied(100, 100, 118, 135)
    } else {
        theme::TEXT_PRIMARY
    };

    let ic = Pos2::new(draw_rect.center().x, draw_rect.min.y + 19.0);
    draw_toolbar_icon(p, ic, icon, icon_col);

    p.text(
        Pos2::new(draw_rect.center().x, draw_rect.max.y - 12.0),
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

            let track_col = lerp_color(theme::BG_CARD_ELEVATED, theme::ACCENT_BLUE, anim);
            p.rect_filled(rect, CornerRadius::same(11), track_col);
            p.rect_stroke(
                rect,
                CornerRadius::same(11),
                Stroke::new(
                    1.0f32,
                    if *value { theme::ACCENT_CYAN } else { theme::BORDER },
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

pub fn draw_toolbar_icon(p: &egui::Painter, c: Pos2, icon: ToolbarIcon, col: Color32) {
    let st = Stroke::new(1.7f32, col);
    match icon {
        ToolbarIcon::AddUrl => {
            p.circle_stroke(c, 9.0, st);
            p.line_segment([Pos2::new(c.x - 4.2, c.y), Pos2::new(c.x + 4.2, c.y)], st);
            p.line_segment([Pos2::new(c.x, c.y - 4.2), Pos2::new(c.x, c.y + 4.2)], st);
        }
        ToolbarIcon::Resume => {
            p.circle_stroke(c, 9.0, st);
            let pts = vec![
                Pos2::new(c.x - 2.8, c.y - 4.2),
                Pos2::new(c.x + 4.8, c.y),
                Pos2::new(c.x - 2.8, c.y + 4.2),
            ];
            p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
        }
        ToolbarIcon::ResumeAll => {
            let pts1 = vec![
                Pos2::new(c.x - 7.0, c.y - 4.8),
                Pos2::new(c.x - 0.5, c.y),
                Pos2::new(c.x - 7.0, c.y + 4.8),
            ];
            let pts2 = vec![
                Pos2::new(c.x + 0.5, c.y - 4.8),
                Pos2::new(c.x + 7.0, c.y),
                Pos2::new(c.x + 0.5, c.y + 4.8),
            ];
            p.add(egui::Shape::convex_polygon(pts1, col, Stroke::NONE));
            p.add(egui::Shape::convex_polygon(pts2, col, Stroke::NONE));
        }
        ToolbarIcon::Pause => {
            p.circle_stroke(c, 9.0, st);
            p.line_segment([Pos2::new(c.x - 2.8, c.y - 3.8), Pos2::new(c.x - 2.8, c.y + 3.8)], Stroke::new(2.0f32, col));
            p.line_segment([Pos2::new(c.x + 2.8, c.y - 3.8), Pos2::new(c.x + 2.8, c.y + 3.8)], Stroke::new(2.0f32, col));
        }
        ToolbarIcon::Stop => {
            p.circle_stroke(c, 9.0, st);
            p.rect_filled(Rect::from_center_size(c, Vec2::splat(7.0)), CornerRadius::same(1), col);
        }
        ToolbarIcon::Delete => {
            let r = Rect::from_center_size(Pos2::new(c.x, c.y + 1.5), Vec2::new(10.5, 11.5));
            p.rect_stroke(r, CornerRadius::same(2), st, StrokeKind::Inside);
            p.line_segment([Pos2::new(c.x - 7.0, c.y - 5.2), Pos2::new(c.x + 7.0, c.y - 5.2)], st);
            p.line_segment([Pos2::new(c.x - 2.8, c.y - 7.6), Pos2::new(c.x + 2.8, c.y - 7.6)], st);
        }
        ToolbarIcon::PauseAll => {
            p.rect_stroke(Rect::from_center_size(c, Vec2::splat(16.0)), CornerRadius::same(4), st, StrokeKind::Inside);
            p.rect_filled(Rect::from_center_size(c, Vec2::splat(6.5)), CornerRadius::same(1), col);
        }
        ToolbarIcon::ClearDone => {
            p.line_segment([Pos2::new(c.x - 6.5, c.y - 3.8), Pos2::new(c.x + 6.5, c.y - 3.8)], st);
            p.line_segment([Pos2::new(c.x - 4.5, c.y + 1.0), Pos2::new(c.x + 4.5, c.y + 1.0)], st);
            p.line_segment([Pos2::new(c.x - 2.0, c.y + 5.8), Pos2::new(c.x + 5.5, c.y + 5.8)], st);
        }
        ToolbarIcon::Batch => {
            p.rect_stroke(Rect::from_center_size(c, Vec2::new(14.5, 13.5)), CornerRadius::same(3), st, StrokeKind::Inside);
            p.line_segment([Pos2::new(c.x - 3.8, c.y - 2.2), Pos2::new(c.x + 3.8, c.y - 2.2)], st);
            p.line_segment([Pos2::new(c.x - 3.8, c.y + 2.2), Pos2::new(c.x + 3.8, c.y + 2.2)], st);
        }
        ToolbarIcon::Collector => {
            p.circle_stroke(Pos2::new(c.x - 2.0, c.y - 2.0), 5.8, st);
            p.line_segment([Pos2::new(c.x + 2.6, c.y + 2.6), Pos2::new(c.x + 8.0, c.y + 8.0)], Stroke::new(2.0f32, col));
        }
        ToolbarIcon::Extension => {
            p.rect_stroke(Rect::from_center_size(c, Vec2::splat(14.5)), CornerRadius::same(4), st, StrokeKind::Inside);
            p.circle_filled(c, 2.8, col);
        }
        ToolbarIcon::Settings => {
            p.circle_stroke(c, 6.8, st);
            p.circle_filled(c, 2.5, col);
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

/// ABDM-style horizontal Part Info segment ticks (Green completed, Yellow active, Dark pending)
pub fn draw_mini_segments(ui: &mut Ui, segments: &[SegmentInfo]) {
    if segments.is_empty() {
        return;
    }
    let width = ui.available_width().max(80.0);
    let height = 8.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let p = ui.painter();

    let n = segments.len() as f32;
    let gap = 3.0;
    let seg_w = ((rect.width() - gap * (n - 1.0)) / n).max(3.0);

    for (i, seg) in segments.iter().enumerate() {
        let x = rect.min.x + (i as f32) * (seg_w + gap);
        let seg_rect = Rect::from_min_size(Pos2::new(x, rect.min.y), Vec2::new(seg_w, height));
        p.rect_filled(seg_rect, CornerRadius::same(3), theme::BG_INPUT);

        let prog = seg.progress();
        if prog > 0.0 || seg.state == SegmentState::Active {
            let color = match seg.state {
                SegmentState::Completed => theme::SUCCESS,
                SegmentState::Active => theme::WARNING,
                SegmentState::Failed => theme::DANGER,
                SegmentState::Pending => theme::TEXT_MUTED,
            };
            let fill = Rect::from_min_size(
                seg_rect.min,
                Vec2::new((seg_w * prog.max(0.15)).min(seg_w), height),
            );
            p.rect_filled(fill, CornerRadius::same(3), color);
        }
    }
}

pub fn draw_sparkline(ui: &mut Ui, samples: &[f64], height: f32) {
    let width = ui.available_width().max(120.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let p = ui.painter();

    p.rect_filled(rect, CornerRadius::same(7), theme::BG_INPUT);
    p.rect_stroke(
        rect,
        CornerRadius::same(7),
        Stroke::new(1.0f32, theme::BORDER),
        StrokeKind::Inside,
    );

    if samples.len() < 2 {
        return;
    }
    let has_data = samples.iter().any(|&v| v > 1.0);
    if !has_data {
        p.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "0 B/s",
            egui::FontId::proportional(10.0),
            theme::TEXT_SECONDARY,
        );
        return;
    }

    let max_val = samples.iter().copied().fold(1024.0f64, f64::max);
    let inner = rect.shrink(5.0);
    let step_x = inner.width() / (samples.len() - 1) as f32;

    let mut pts = Vec::with_capacity(samples.len());
    for (i, &v) in samples.iter().enumerate() {
        let x = inner.min.x + i as f32 * step_x;
        let norm = (v / max_val).clamp(0.0, 1.0) as f32;
        let y = inner.max.y - norm * inner.height();
        pts.push(Pos2::new(x, y));
    }

    for (i, win) in pts.windows(2).enumerate() {
        let t = i as f32 / (pts.len() - 1).max(1) as f32;
        p.line_segment([win[0], win[1]], Stroke::new(1.8f32, gradient_accent(t)));
    }

    if height >= 28.0 {
        if let Some(&raw_max) = samples.iter().max_by(|a, b| a.total_cmp(b)) {
            if raw_max > 1.0 {
                p.text(
                    Pos2::new(inner.max.x - 2.0, inner.min.y + 1.0),
                    egui::Align2::RIGHT_TOP,
                    format!("Peak: {}", nova_core::format_speed(raw_max)),
                    egui::FontId::proportional(9.5),
                    Color32::from_rgba_unmultiplied(
                        theme::ACCENT_CYAN.r(),
                        theme::ACCENT_CYAN.g(),
                        theme::ACCENT_CYAN.b(),
                        210,
                    ),
                );
            }
        }
    }
}

pub fn primary_button(ui: &mut Ui, label: &str) -> egui::Response {
    gradient_outline_button(ui, label, Vec2::new(136.0, 34.0))
}

pub fn danger_button(ui: &mut Ui, label: &str) -> egui::Response {
    let btn = egui::Button::new(RichText::new(label).strong().color(Color32::WHITE))
        .fill(Color32::from_rgb(165, 32, 36))
        .stroke(Stroke::new(1.0f32, theme::DANGER))
        .corner_radius(CornerRadius::same(8));
    ui.add(btn)
}

/// Crisp ABDM-style rounded icon tile button (#22222B fill, 1px #2E2E3A border, vibrant accent icon)
pub fn icon_tile_button(
    ui: &mut Ui,
    icon: ToolbarIcon,
    accent: Color32,
    size: f32,
    enabled: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::splat(size),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let hover_t = ui.ctx().animate_bool_responsive(resp.id, enabled && resp.hovered());
    let pressed = enabled && resp.is_pointer_button_down_on();
    let p = ui.painter();

    let fill = if !enabled {
        Color32::from_rgba_unmultiplied(30, 30, 38, 120)
    } else if pressed {
        Color32::from_rgb(46, 46, 62)
    } else if hover_t > 0.05 {
        lerp_color(Color32::from_rgb(34, 34, 44), Color32::from_rgb(44, 44, 58), hover_t)
    } else {
        Color32::from_rgb(34, 34, 44)
    };
    let border_col = if !enabled {
        theme::BORDER_SUBTLE
    } else if hover_t > 0.05 {
        lerp_color(theme::BORDER, accent, 0.55 * hover_t)
    } else {
        theme::BORDER
    };

    p.rect_filled(rect, CornerRadius::same(8), fill);
    p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0f32, border_col), StrokeKind::Inside);

    let icon_col = if !enabled {
        Color32::from_rgba_unmultiplied(126, 128, 148, 150)
    } else {
        lerp_color(accent, Color32::WHITE, hover_t * 0.28)
    };
    draw_toolbar_icon(p, rect.center(), icon, icon_col);
    resp
}

/// Sleek segmented pill tab with Cyan -> Purple gradient bottom underline when active
pub fn segmented_tab_pill(ui: &mut Ui, label: &str, active: bool) -> egui::Response {
    let font = egui::FontId::proportional(12.5);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), theme::TEXT_PRIMARY);
    let w = (galley.size().x + 28.0).max(66.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 32.0), Sense::click());
    let hovered = resp.hovered();
    let p = ui.painter();

    if active {
        p.rect_filled(rect, CornerRadius::same(7), theme::BG_CARD_ELEVATED);
        p.rect_stroke(rect, CornerRadius::same(7), Stroke::new(1.0f32, Color32::from_rgb(64, 64, 82)), StrokeKind::Inside);
        // Gradient bottom underline
        let steps = 10usize;
        let bar_w = rect.width() - 16.0;
        let step_w = bar_w / steps as f32;
        for i in 0..steps {
            let t = i as f32 / (steps - 1) as f32;
            let x0 = rect.min.x + 8.0 + i as f32 * step_w;
            p.rect_filled(
                Rect::from_min_size(Pos2::new(x0, rect.max.y - 2.5), Vec2::new(step_w + 0.5, 2.2)),
                CornerRadius::ZERO,
                gradient_accent(t),
            );
        }
    } else if hovered {
        p.rect_filled(rect, CornerRadius::same(7), Color32::from_rgba_unmultiplied(36, 36, 46, 150));
    }

    let col = if active {
        theme::TEXT_PRIMARY
    } else if hovered {
        Color32::from_rgb(212, 212, 226)
    } else {
        theme::TEXT_SECONDARY
    };
    p.text(rect.center(), egui::Align2::CENTER_CENTER, label, font, col);
    resp
}

/// Vibrant rounded file-type badge for download rows (replaces tiny monochrome dots)
pub fn draw_file_type_badge(p: &egui::Painter, center: Pos2, tag: &str, accent: Color32) {
    let rect = Rect::from_center_size(center, Vec2::new(34.0, 34.0));
    let bg = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 30);
    let border = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 115);
    p.rect_filled(rect, CornerRadius::same(9), bg);
    p.rect_stroke(rect, CornerRadius::same(9), Stroke::new(1.0f32, border), StrokeKind::Inside);

    let short = if tag.len() > 4 { &tag[..4] } else { tag };
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        short,
        egui::FontId::proportional(10.0),
        lerp_color(accent, Color32::WHITE, 0.25),
    );
}
