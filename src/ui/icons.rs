//! Icons drawn with the painter: crisp at any scale, no font or image dependency.

use egui::epaint::PathStroke;
use egui::{
    Color32, CornerRadius, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, pos2, vec2,
};

use super::theme::pal_ui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Play,
    Stop,
    Pause,
    Restart,
    Trash,
    Terminal,
    Logs,
    Back,
    Search,
    Copy,
    Plus,
    Refresh,
    Sun,
    Moon,
    ChevronRight,
    ChevronDown,
    Check,
    Cross,
    Home,
    Box,
    Layers,
    Cylinder,
    Network,
    Sliders,
    Info,
    Pulse,
    Download,
    Broom,
}

fn line(p: &Painter, a: Pos2, b: Pos2, s: Stroke) {
    p.line_segment([a, b], s);
}

fn poly(p: &Painter, pts: Vec<Pos2>, s: Stroke) {
    p.add(Shape::line(pts, PathStroke::new(s.width, s.color)));
}

fn closed(p: &Painter, pts: Vec<Pos2>, s: Stroke) {
    p.add(Shape::closed_line(pts, PathStroke::new(s.width, s.color)));
}

fn arc(c: Pos2, r: f32, from_deg: f32, to_deg: f32, n: usize) -> Vec<Pos2> {
    (0..=n)
        .map(|i| {
            let t = from_deg + (to_deg - from_deg) * i as f32 / n as f32;
            let a = t.to_radians();
            pos2(c.x + r * a.cos(), c.y + r * a.sin())
        })
        .collect()
}

/// Draws `icon` centered in `rect` (a square of about 14-20 px works best).
pub fn paint(p: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let c = rect.center();
    let u = rect.width().min(rect.height()) / 16.0; // one design unit
    let s = Stroke::new((1.5 * u).max(1.2), color);
    let at = |x: f32, y: f32| pos2(c.x + x * u, c.y + y * u);
    match icon {
        Icon::Play => {
            p.add(Shape::convex_polygon(
                vec![at(-4.0, -6.0), at(-4.0, 6.0), at(6.0, 0.0)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Stop => {
            p.rect_filled(
                Rect::from_center_size(c, vec2(10.0 * u, 10.0 * u)),
                CornerRadius::same((1.5 * u) as u8),
                color,
            );
        }
        Icon::Pause => {
            for x in [-3.5, 3.5] {
                p.rect_filled(
                    Rect::from_center_size(at(x, 0.0), vec2(3.4 * u, 11.0 * u)),
                    CornerRadius::same(1),
                    color,
                );
            }
        }
        Icon::Restart => {
            poly(p, arc(c, 5.5 * u, -60.0, 230.0, 20), s);
            let tip = at(
                5.5 * (-60f32).to_radians().cos(),
                5.5 * (-60f32).to_radians().sin(),
            );
            p.add(Shape::convex_polygon(
                vec![
                    tip + vec2(-u, -4.0 * u),
                    tip + vec2(-u, 3.0 * u),
                    tip + vec2(5.0 * u, -u),
                ],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Trash => {
            line(p, at(-6.0, -4.5), at(6.0, -4.5), s);
            line(p, at(-2.0, -4.5), at(-2.0, -6.5), s);
            line(p, at(2.0, -4.5), at(2.0, -6.5), s);
            line(p, at(-2.0, -6.5), at(2.0, -6.5), s);
            poly(
                p,
                vec![at(-4.5, -4.0), at(-3.8, 6.5), at(3.8, 6.5), at(4.5, -4.0)],
                s,
            );
            line(p, at(-1.5, -1.5), at(-1.5, 4.0), s);
            line(p, at(1.5, -1.5), at(1.5, 4.0), s);
        }
        Icon::Terminal => {
            p.rect_stroke(
                Rect::from_center_size(c, vec2(14.0 * u, 11.0 * u)),
                CornerRadius::same((2.0 * u) as u8),
                s,
                egui::StrokeKind::Inside,
            );
            poly(p, vec![at(-4.0, -2.5), at(-1.0, 0.0), at(-4.0, 2.5)], s);
            line(p, at(1.0, 2.5), at(4.5, 2.5), s);
        }
        Icon::Logs => {
            for (i, w) in [11.0, 8.0, 12.0, 6.0].iter().enumerate() {
                let y = -5.5 + i as f32 * 3.7;
                line(p, at(-6.0, y), at(-6.0 + w, y), s);
            }
        }
        Icon::Back => {
            line(p, at(6.0, 0.0), at(-6.0, 0.0), s);
            poly(p, vec![at(-1.5, -4.5), at(-6.0, 0.0), at(-1.5, 4.5)], s);
        }
        Icon::Search => {
            p.circle_stroke(at(-1.5, -1.5), 4.6 * u, s);
            line(p, at(1.8, 1.8), at(6.0, 6.0), s);
        }
        Icon::Copy => {
            p.rect_stroke(
                Rect::from_min_size(at(-2.0, -6.0), vec2(8.0 * u, 9.5 * u)),
                CornerRadius::same(1),
                s,
                egui::StrokeKind::Inside,
            );
            p.rect_stroke(
                Rect::from_min_size(at(-6.0, -2.5), vec2(8.0 * u, 9.5 * u)),
                CornerRadius::same(1),
                s,
                egui::StrokeKind::Inside,
            );
        }
        Icon::Plus => {
            line(p, at(-5.5, 0.0), at(5.5, 0.0), s);
            line(p, at(0.0, -5.5), at(0.0, 5.5), s);
        }
        Icon::Refresh => {
            poly(p, arc(c, 5.5 * u, 20.0, 300.0, 20), s);
            let a = 300f32.to_radians();
            let tip = at(5.5 * a.cos(), 5.5 * a.sin());
            p.add(Shape::convex_polygon(
                vec![
                    tip + vec2(-3.5 * u, -3.0 * u),
                    tip + vec2(3.0 * u, -3.5 * u),
                    tip + vec2(0.5 * u, 3.0 * u),
                ],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Sun => {
            p.circle_stroke(c, 3.2 * u, s);
            for i in 0..8 {
                let a = (i as f32 * 45.0).to_radians();
                let (dx, dy) = (a.cos(), a.sin());
                line(p, at(5.2 * dx, 5.2 * dy), at(7.0 * dx, 7.0 * dy), s);
            }
        }
        Icon::Moon => {
            let mut pts = arc(at(0.0, 0.0), 6.0 * u, 40.0, 320.0, 24);
            // Inner edge: a smaller circle shifted towards the opening.
            let mut inner = arc(at(2.6, -2.6), 5.0 * u, 300.0, 60.0 - 360.0, 16);
            inner.reverse();
            pts.append(&mut inner);
            closed(p, pts, s);
        }
        Icon::ChevronRight => poly(p, vec![at(-2.5, -5.0), at(2.5, 0.0), at(-2.5, 5.0)], s),
        Icon::ChevronDown => poly(p, vec![at(-5.0, -2.5), at(0.0, 2.5), at(5.0, -2.5)], s),
        Icon::Check => poly(p, vec![at(-5.5, 0.5), at(-2.0, 4.0), at(5.5, -4.5)], s),
        Icon::Cross => {
            line(p, at(-4.5, -4.5), at(4.5, 4.5), s);
            line(p, at(4.5, -4.5), at(-4.5, 4.5), s);
        }
        Icon::Home => {
            poly(p, vec![at(-7.0, 0.0), at(0.0, -6.5), at(7.0, 0.0)], s);
            poly(
                p,
                vec![at(-5.0, -1.5), at(-5.0, 6.0), at(5.0, 6.0), at(5.0, -1.5)],
                s,
            );
            poly(
                p,
                vec![at(-1.6, 6.0), at(-1.6, 2.0), at(1.6, 2.0), at(1.6, 6.0)],
                s,
            );
        }
        Icon::Box => {
            closed(
                p,
                vec![
                    at(0.0, -7.0),
                    at(6.5, -3.5),
                    at(6.5, 3.5),
                    at(0.0, 7.0),
                    at(-6.5, 3.5),
                    at(-6.5, -3.5),
                ],
                s,
            );
            poly(p, vec![at(-6.5, -3.5), at(0.0, 0.0), at(6.5, -3.5)], s);
            line(p, at(0.0, 0.0), at(0.0, 7.0), s);
        }
        Icon::Layers => {
            for (i, y) in [-1.5f32, 2.0, 5.5].iter().enumerate() {
                let pts = vec![
                    at(0.0, y - 4.0),
                    at(7.0, *y),
                    at(0.0, y + 4.0),
                    at(-7.0, *y),
                ];
                if i == 0 {
                    closed(p, pts, s);
                } else {
                    poly(p, vec![pts[3], pts[2], pts[1]], s);
                }
            }
        }
        Icon::Cylinder => {
            let top = at(0.0, -4.5);
            p.add(Shape::ellipse_stroke(top, vec2(6.0 * u, 2.2 * u), s));
            line(p, at(-6.0, -4.5), at(-6.0, 4.5), s);
            line(p, at(6.0, -4.5), at(6.0, 4.5), s);
            poly(
                p,
                arc(at(0.0, 4.5), 6.0 * u, 0.0, 180.0, 16)
                    .into_iter()
                    .map(|q| pos2(q.x, c.y + 4.5 * u + (q.y - (c.y + 4.5 * u)) * 0.37))
                    .collect(),
                s,
            );
        }
        Icon::Network => {
            let pts = [at(0.0, -5.0), at(-5.5, 4.5), at(5.5, 4.5)];
            closed(
                p,
                pts.to_vec(),
                Stroke::new(s.width * 0.8, color.linear_multiply(0.7)),
            );
            for q in pts {
                p.circle_filled(q, 2.2 * u, color);
            }
        }
        Icon::Sliders => {
            for (i, (y, x)) in [(-5.0f32, -2.0f32), (0.0, 3.0), (5.0, -3.0)]
                .iter()
                .enumerate()
            {
                let _ = i;
                line(p, at(-7.0, *y), at(7.0, *y), s);
                p.circle_filled(at(*x, *y), 2.2 * u, color);
            }
        }
        Icon::Info => {
            p.circle_stroke(c, 6.5 * u, s);
            line(p, at(0.0, -0.5), at(0.0, 3.5), s);
            p.circle_filled(at(0.0, -3.2), 0.9 * u, color);
        }
        Icon::Pulse => {
            poly(
                p,
                vec![
                    at(-7.0, 0.0),
                    at(-3.5, 0.0),
                    at(-1.5, -5.5),
                    at(1.5, 5.5),
                    at(3.5, 0.0),
                    at(7.0, 0.0),
                ],
                s,
            );
        }
        Icon::Download => {
            line(p, at(0.0, -6.0), at(0.0, 3.5), s);
            poly(p, vec![at(-4.0, 0.0), at(0.0, 4.0), at(4.0, 0.0)], s);
            line(p, at(-6.0, 6.5), at(6.0, 6.5), s);
        }
        Icon::Broom => {
            line(p, at(5.5, -6.5), at(-1.0, 0.5), s);
            closed(
                p,
                vec![at(-1.0, 0.5), at(-6.5, 6.5), at(1.0, 6.5), at(3.0, 2.5)],
                s,
            );
            line(p, at(-3.5, 3.5), at(-1.5, 6.5), s);
        }
    }
}

/// A square icon button with hover feedback. `danger` tints it red on hover.
pub fn button(ui: &mut Ui, icon: Icon, tip: &str, enabled: bool) -> Response {
    button_colored(ui, icon, tip, enabled, None)
}

pub fn button_colored(
    ui: &mut Ui,
    icon: Icon,
    tip: &str,
    enabled: bool,
    hover: Option<Color32>,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    paint_button(ui, rect, &resp, icon, enabled, hover);
    let resp = resp.on_hover_text(tip);
    if enabled {
        resp
    } else {
        resp.on_disabled_hover_text(tip)
    }
}

pub fn paint_button(
    ui: &Ui,
    rect: Rect,
    resp: &Response,
    icon: Icon,
    enabled: bool,
    hover: Option<Color32>,
) {
    let p = pal_ui(ui);
    let hovered = resp.hovered() && enabled;
    if hovered {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), p.card_hover);
    }
    let color = if !enabled {
        p.muted.linear_multiply(0.4)
    } else if hovered {
        hover.unwrap_or(p.accent)
    } else {
        p.muted
    };
    paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), vec2(15.0, 15.0)),
        icon,
        color,
    );
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(1.0, p.accent),
            egui::StrokeKind::Inside,
        );
    }
}

/// An icon followed by a label, as a button.
pub fn labeled(ui: &mut Ui, icon: Icon, text: &str, enabled: bool) -> Response {
    let p = pal_ui(ui);
    let font = egui::TextStyle::Button.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, p.text);
    let size = vec2(30.0 + galley.size().x, 26.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered() && enabled;
    let fill = if hovered { p.card_hover } else { p.card };
    ui.painter().rect(
        rect,
        CornerRadius::same(6),
        fill,
        Stroke::new(
            1.0,
            if hovered {
                p.accent.linear_multiply(0.7)
            } else {
                p.border
            },
        ),
        egui::StrokeKind::Inside,
    );
    let col = if enabled {
        p.text
    } else {
        p.muted.linear_multiply(0.5)
    };
    paint(
        ui.painter(),
        Rect::from_center_size(pos2(rect.left() + 14.0, rect.center().y), vec2(14.0, 14.0)),
        icon,
        if enabled { p.accent } else { col },
    );
    ui.painter().galley(
        pos2(rect.left() + 26.0, rect.center().y - galley.size().y / 2.0),
        galley,
        col,
    );
    resp
}
