//! Small reusable pieces: cards, pills, charts, tabs, empty states.

use std::collections::VecDeque;

use egui::{
    Align2, Color32, CornerRadius, FontId, Margin, Painter, Pos2, Rect, Response, RichText, Sense,
    Shape, Stroke, StrokeKind, TextEdit, Ui, pos2, vec2,
};

use super::icons::{self, Icon};
use super::theme::{Pal, pal_ui};

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = pal_ui(ui);
    egui::Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
        .show(ui, add)
        .inner
}

pub fn muted(ui: &mut Ui, text: impl Into<String>) {
    let p = pal_ui(ui);
    ui.label(RichText::new(text.into()).color(p.muted));
}

pub fn small_muted(ui: &mut Ui, text: impl Into<String>) {
    let p = pal_ui(ui);
    ui.label(RichText::new(text.into()).color(p.muted).small());
}

pub fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).heading().strong());
}

/// A small rounded tag.
pub fn pill(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let font = FontId::proportional(11.5);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, color);
    let size = galley.size() + vec2(12.0, 4.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(9), color.linear_multiply(0.16));
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, color);
    resp
}

pub fn dot(painter: &Painter, center: Pos2, color: Color32, radius: f32) {
    painter.circle_filled(center, radius, color);
}

/// Filled line chart of `points` inside `rect`. `ymax` fixes the scale; `None` autoscales
/// with a little headroom.
pub fn sparkline(
    painter: &Painter,
    rect: Rect,
    points: &VecDeque<f32>,
    color: Color32,
    ymax: Option<f32>,
) {
    if points.len() < 2 || rect.width() < 4.0 {
        return;
    }
    let max = ymax.unwrap_or_else(|| {
        let m = points.iter().copied().fold(0.0f32, f32::max);
        (m * 1.15).max(f32::EPSILON)
    });
    let max = max.max(f32::EPSILON);
    let n = crate::stats::HISTORY_LEN.max(points.len());
    let step = rect.width() / (n - 1) as f32;
    let x0 = rect.right() - step * (points.len() - 1) as f32;
    let pts: Vec<Pos2> = points
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let t = (v / max).clamp(0.0, 1.0);
            pos2(x0 + step * i as f32, rect.bottom() - t * rect.height())
        })
        .collect();
    let mut fill = pts.clone();
    fill.push(pos2(pts[pts.len() - 1].x, rect.bottom()));
    fill.push(pos2(pts[0].x, rect.bottom()));
    painter.add(Shape::convex_polygon(
        fill,
        color.linear_multiply(0.14),
        Stroke::NONE,
    ));
    painter.add(Shape::line(pts, Stroke::new(1.5, color)));
}

/// A titled chart card: label, current value, the series and its scale.
#[allow(clippy::too_many_arguments)]
pub fn chart(
    ui: &mut Ui,
    title: &str,
    value: &str,
    points: &VecDeque<f32>,
    color: Color32,
    scale_label: &str,
    ymax: Option<f32>,
    height: f32,
) {
    let p = pal_ui(ui);
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).color(p.muted).small());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(scale_label).color(p.muted).small());
            });
        });
        ui.label(RichText::new(value).size(20.0).strong());
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(4),
            p.bg.linear_multiply(if p.dark { 0.6 } else { 1.0 }),
        );
        for f in [0.25, 0.5, 0.75] {
            let y = rect.bottom() - rect.height() * f;
            ui.painter().line_segment(
                [pos2(rect.left(), y), pos2(rect.right(), y)],
                Stroke::new(1.0, p.border.linear_multiply(0.5)),
            );
        }
        sparkline(
            &ui.painter().with_clip_rect(rect),
            rect,
            points,
            color,
            ymax,
        );
    });
}

pub fn bar(painter: &Painter, rect: Rect, frac: f32, color: Color32, track: Color32) {
    painter.rect_filled(rect, CornerRadius::same(3), track);
    let w = rect.width() * frac.clamp(0.0, 1.0);
    if w > 0.5 {
        painter.rect_filled(
            Rect::from_min_size(rect.min, vec2(w, rect.height())),
            CornerRadius::same(3),
            color,
        );
    }
}

/// A clickable filter chip.
pub fn chip(ui: &mut Ui, text: &str, selected: bool) -> Response {
    let p = pal_ui(ui);
    let font = FontId::proportional(12.5);
    let color = if selected { p.on_accent } else { p.text };
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, color);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + vec2(18.0, 8.0), Sense::click());
    let fill = if selected {
        p.accent
    } else if resp.hovered() {
        p.card_hover
    } else {
        p.card
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(13),
        fill,
        Stroke::new(1.0, if selected { p.accent } else { p.border }),
        StrokeKind::Inside,
    );
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, color);
    resp
}

/// Horizontal tabs; returns true when the selection changed.
pub fn tab_bar(ui: &mut Ui, items: &[&str], selected: &mut usize) -> bool {
    let p = pal_ui(ui);
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (i, label) in items.iter().enumerate() {
            let is = *selected == i;
            let color = if is { p.text } else { p.muted };
            let galley = ui.painter().layout_no_wrap(
                (*label).to_string(),
                FontId::proportional(13.5),
                color,
            );
            let (rect, resp) =
                ui.allocate_exact_size(galley.size() + vec2(22.0, 14.0), Sense::click());
            if resp.hovered() && !is {
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(6), p.card_hover);
            }
            ui.painter().galley(
                rect.center() - galley.size() / 2.0 - vec2(0.0, 1.0),
                galley,
                color,
            );
            if is {
                ui.painter().rect_filled(
                    Rect::from_min_max(
                        pos2(rect.left() + 8.0, rect.bottom() - 2.5),
                        pos2(rect.right() - 8.0, rect.bottom()),
                    ),
                    CornerRadius::same(2),
                    p.accent,
                );
            }
            if resp.clicked() && !is {
                *selected = i;
                changed = true;
            }
        }
    });
    changed
}

/// Search field with a magnifier. Returns the response of the text edit.
pub fn search_box(
    ui: &mut Ui,
    id: egui::Id,
    text: &mut String,
    hint: &str,
    width: f32,
) -> Response {
    let p = pal_ui(ui);
    let h = 28.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(6),
        if p.dark { p.term_bg } else { Color32::WHITE },
    );
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0, p.border),
        StrokeKind::Inside,
    );
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(rect.left() + 14.0, rect.center().y), vec2(14.0, 14.0)),
        Icon::Search,
        p.muted,
    );
    let inner = Rect::from_min_max(
        pos2(rect.left() + 28.0, rect.top() + 2.0),
        pos2(rect.right() - 6.0, rect.bottom() - 2.0),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.add(
        TextEdit::singleline(text)
            .id(id)
            .hint_text(hint)
            .frame(egui::Frame::NONE)
            .desired_width(inner.width()),
    )
}

pub fn empty_state(ui: &mut Ui, icon: Icon, title: &str, body: &str) {
    let p = pal_ui(ui);
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.28).clamp(16.0, 160.0));
        let (rect, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
        icons::paint(ui.painter(), rect, icon, p.muted.linear_multiply(0.7));
        ui.add_space(6.0);
        ui.label(RichText::new(title).size(17.0).strong());
        ui.label(RichText::new(body).color(p.muted));
    });
}

/// `Key  value` row for detail grids.
pub fn kv(ui: &mut Ui, key: &str, value: &str) {
    let p = pal_ui(ui);
    ui.label(RichText::new(key).color(p.muted));
    ui.add(egui::Label::new(RichText::new(value).monospace()).wrap());
    ui.end_row();
}

pub fn primary_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let p = pal_ui(ui);
    let font = FontId::proportional(13.5);
    let color = if enabled { p.on_accent } else { p.muted };
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, color);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 24.0, 28.0), Sense::click());
    let fill = if !enabled {
        p.card_hover
    } else if resp.hovered() {
        p.accent.linear_multiply(0.88)
    } else {
        p.accent
    };
    ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, color);
    if enabled {
        resp
    } else {
        resp.on_hover_cursor(egui::CursorIcon::NotAllowed)
    }
}

pub fn danger_button(ui: &mut Ui, text: &str) -> Response {
    let p = pal_ui(ui);
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_string(), FontId::proportional(13.5), Color32::WHITE);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 24.0, 28.0), Sense::click());
    let fill = if resp.hovered() {
        p.err.linear_multiply(0.85)
    } else {
        p.err
    };
    ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
    resp
}

pub fn text_at(
    painter: &Painter,
    pos: Pos2,
    align: Align2,
    text: &str,
    font: FontId,
    color: Color32,
) -> Rect {
    painter.text(pos, align, text, font, color)
}

/// Section label above a group of controls.
pub fn section(ui: &mut Ui, text: &str) {
    let p: &Pal = pal_ui(ui);
    ui.add_space(4.0);
    ui.label(
        RichText::new(text.to_uppercase())
            .color(p.muted)
            .small()
            .strong(),
    );
}

/// Colors a usage percentage: calm, then amber, then red.
pub fn load_color(p: &Pal, percent: f64) -> Color32 {
    if percent >= 90.0 {
        p.err
    } else if percent >= 70.0 {
        p.warn
    } else {
        p.accent
    }
}
