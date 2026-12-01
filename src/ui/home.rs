//! The landing page: counts, total resource use, the busiest containers.

use std::time::{Duration, Instant};

use egui::{Align2, CornerRadius, FontId, RichText, ScrollArea, Sense, Ui, pos2, vec2};

use super::icons::Icon;
use super::theme::{Pal, pal_ui};
use super::widgets::{self, card, chart, empty_state};
use super::{Ctx, DetailTab, Nav, Page};
use crate::format;
use crate::stats::Series;

#[derive(Default)]
pub struct HomeUi {
    cpu: Series,
    mem: Series,
    last_push: Option<Instant>,
}

impl HomeUi {
    /// Feeds the totals once a second, whatever the frame rate.
    pub fn sample(&mut self, cpu: f64, mem: u64) {
        let due = self
            .last_push
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
        if due {
            self.cpu.push(cpu as f32);
            self.mem.push(mem as f32);
            self.last_push = Some(Instant::now());
        }
    }
}

pub fn show(ui: &mut Ui, ctx: &mut Ctx, st: &mut HomeUi) {
    let p = pal_ui(ui);
    let (cpu, mem) = ctx.core.usage_totals();
    st.sample(cpu, mem);
    let counts = ctx.core.counts();
    let total = ctx.core.containers.len();

    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.add_space(2.0);
        // Tiles.
        let tiles: [(&str, String, egui::Color32, Page); 5] = [
            ("Running", counts.running.to_string(), p.ok, Page::Containers),
            ("Paused / stopped", format!("{}", counts.paused + counts.stopped), p.idle, Page::Containers),
            ("Images", ctx.core.images.len().to_string(), p.accent, Page::Images),
            ("Volumes", ctx.core.volumes.len().to_string(), p.accent, Page::Volumes),
            ("Networks", ctx.core.networks.len().to_string(), p.accent, Page::Networks),
        ];
        let w = ui.available_width();
        let gap = 10.0;
        let tw = ((w - gap * 4.0) / 5.0).max(110.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (label, value, color, page) in &tiles {
                let (rect, resp) = ui.allocate_exact_size(vec2(tw, 74.0), Sense::click());
                let hov = resp.hovered();
                ui.painter().rect(
                    rect,
                    CornerRadius::same(8),
                    if hov { p.card_hover } else { p.card },
                    egui::Stroke::new(1.0, if hov { p.accent.linear_multiply(0.6) } else { p.border }),
                    egui::StrokeKind::Inside,
                );
                ui.painter().text(
                    pos2(rect.left() + 14.0, rect.top() + 28.0),
                    Align2::LEFT_CENTER,
                    value,
                    FontId::proportional(28.0),
                    *color,
                );
                ui.painter().text(
                    pos2(rect.left() + 14.0, rect.bottom() - 16.0),
                    Align2::LEFT_CENTER,
                    label,
                    FontId::proportional(12.0),
                    p.muted,
                );
                if resp.clicked() {
                    ctx.nav.push(Nav::Page(*page));
                }
            }
        });
        ui.add_space(10.0);

        // Aggregate charts.
        ui.columns(2, |cols| {
            chart(
                &mut cols[0],
                "CPU, all containers",
                &format!("{cpu:.1}%"),
                &st.cpu.points,
                p.accent,
                "100% = one core",
                None,
                86.0,
            );
            let limit = ctx.core.info.as_ref().map(|i| i.mem_total).filter(|m| *m > 0);
            chart(
                &mut cols[1],
                "Memory, all containers",
                &match limit {
                    Some(l) => format!("{} of {}", format::bytes(mem), format::bytes(l)),
                    None => format::bytes(mem),
                },
                &st.mem.points,
                p.warn,
                "",
                limit.map(|l| l as f32),
                86.0,
            );
        });
        ui.add_space(10.0);

        if total == 0 && ctx.core.containers_loaded {
            empty_state(
                ui,
                Icon::Box,
                "No containers yet",
                "Start one with `docker run` or `docker compose up`; it appears here within two seconds.",
            );
            return;
        }

        ui.columns(2, |cols| {
            busiest(&mut cols[0], ctx, p);
            projects(&mut cols[1], ctx, p);
        });
    });
}

fn busiest(ui: &mut Ui, ctx: &mut Ctx, p: &Pal) {
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        widgets::section(ui, "Busiest containers");
        let store = ctx.core.stats.clone();
        let store = store.lock().unwrap_or_else(|e| e.into_inner());
        let mut rows: Vec<_> = ctx
            .core
            .containers
            .iter()
            .filter(|c| c.state.is_active())
            .filter_map(|c| store.get(&c.id).and_then(|h| h.last).map(|s| (c, s)))
            .collect();
        rows.sort_by(|a, b| b.1.cpu_percent.total_cmp(&a.1.cpu_percent));
        if rows.is_empty() {
            ui.label(RichText::new("Nothing running").color(p.muted));
        }
        let max_cpu = rows
            .first()
            .map(|r| r.1.cpu_percent)
            .unwrap_or(1.0)
            .max(1.0);
        for (c, s) in rows.into_iter().take(6) {
            let (rect, resp) =
                ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
            if resp.hovered() {
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(5), p.card_hover);
            }
            ui.painter().text(
                pos2(rect.left() + 8.0, rect.center().y),
                Align2::LEFT_CENTER,
                &c.name,
                FontId::proportional(13.0),
                p.text,
            );
            let bx = rect.right() - 220.0;
            widgets::bar(
                ui.painter(),
                egui::Rect::from_min_size(pos2(bx, rect.center().y - 3.0), vec2(80.0, 6.0)),
                (s.cpu_percent / max_cpu) as f32,
                p.accent,
                p.border.linear_multiply(0.6),
            );
            ui.painter().text(
                pos2(bx + 90.0, rect.center().y),
                Align2::LEFT_CENTER,
                format!("{:.1}%", s.cpu_percent),
                FontId::monospace(12.0),
                p.text,
            );
            ui.painter().text(
                pos2(rect.right() - 8.0, rect.center().y),
                Align2::RIGHT_CENTER,
                format::bytes(s.mem_usage),
                FontId::monospace(12.0),
                p.muted,
            );
            if resp.clicked() {
                ctx.nav.push(Nav::Container {
                    id: c.id.clone(),
                    tab: DetailTab::Overview,
                });
            }
        }
    });
}

fn projects(ui: &mut Ui, ctx: &mut Ctx, p: &Pal) {
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        widgets::section(ui, "Compose projects");
        let mut by: std::collections::BTreeMap<&str, (usize, usize)> = Default::default();
        for c in &ctx.core.containers {
            if let Some(name) = c.project() {
                let e = by.entry(name).or_default();
                e.1 += 1;
                if c.state.is_active() {
                    e.0 += 1;
                }
            }
        }
        if by.is_empty() {
            ui.label(RichText::new("No compose projects").color(p.muted));
        }
        for (name, (running, total)) in by {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                let col = if running == total {
                    p.ok
                } else if running == 0 {
                    p.idle
                } else {
                    p.warn
                };
                ui.painter().circle_filled(r.center(), 4.0, col);
                ui.label(RichText::new(name).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{running} of {total} running"))
                            .color(p.muted)
                            .small(),
                    );
                });
            });
        }
        if let Some(info) = &ctx.core.info {
            ui.add_space(8.0);
            widgets::section(ui, "Engine");
            ui.label(format!("{} {}", info.engine_name, info.version));
            widgets::small_muted(
                ui,
                format!(
                    "{} CPUs, {} RAM, {}",
                    info.cpus,
                    format::bytes(info.mem_total),
                    info.os
                ),
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals_are_sampled_once_a_second() {
        let mut h = HomeUi::default();
        h.sample(10.0, 100);
        h.sample(20.0, 200);
        h.sample(30.0, 300);
        assert_eq!(h.cpu.points.len(), 1);
        assert_eq!(h.mem.last(), 100.0);
    }
}
