//! The System page: engine facts, disk usage, prune, settings and the engine list.

use egui::{Align2, FontId, RichText, ScrollArea, Sense, Ui, pos2, vec2};

use super::icons::{self, Icon};
use super::theme::{Pal, pal_ui};
use super::widgets::{self, bar, card, chip, kv, pill, primary_button, section};
use super::{Confirm, ConfirmAction, Ctx};
use crate::endpoint::{Endpoint, Source, normalize_host};
use crate::format;
use crate::model::{PruneKind, UsageRow};
use crate::store::{Settings, ThemeChoice};

/// Something the engine list asks `App` to do (it owns the config file).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EndpointAction {
    Select(usize),
    Add(Endpoint),
    Remove(String),
    Retry,
}

#[derive(Default)]
pub struct SystemUi {
    pub new_label: String,
    pub new_host: String,
    asked_disk: bool,
}

pub fn show(
    ui: &mut Ui,
    ctx: &mut Ctx,
    st: &mut SystemUi,
    settings: &mut Settings,
    out: &mut Vec<EndpointAction>,
) {
    let p = pal_ui(ui);
    if !st.asked_disk && ctx.core.is_connected() {
        st.asked_disk = true;
        ctx.core.fetch_disk();
    }
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.columns(2, |cols| {
                engine_card(&mut cols[0], ctx, p);
                cols[0].add_space(8.0);
                settings_card(&mut cols[0], settings);
                disk_card(&mut cols[1], ctx, p);
                cols[1].add_space(8.0);
                card(&mut cols[1], |ui| {
                    ui.set_width(ui.available_width());
                    section(ui, "Engines");
                    endpoint_list(ui, ctx, st, out);
                });
            });
        });
}

fn engine_card(ui: &mut Ui, ctx: &mut Ctx, p: &Pal) {
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        section(ui, "Engine");
        let Some(i) = ctx.core.info.clone() else {
            ui.label(RichText::new("Not connected").color(p.muted));
            return;
        };
        egui::Grid::new("engine-info")
            .num_columns(2)
            .spacing([16.0, 6.0])
            .show(ui, |ui| {
                kv(ui, "Engine", &format!("{} {}", i.engine_name, i.version));
                kv(ui, "API version", &i.api_version);
                kv(
                    ui,
                    "System",
                    &format!("{} ({}, {})", i.os, i.os_type, i.arch),
                );
                if !i.kernel.is_empty() {
                    kv(ui, "Kernel", &i.kernel);
                }
                if !i.hostname.is_empty() {
                    kv(ui, "Host", &i.hostname);
                }
                kv(ui, "CPUs", &i.cpus.to_string());
                kv(ui, "Memory", &format::bytes(i.mem_total));
                if !i.storage_driver.is_empty() {
                    kv(ui, "Storage driver", &i.storage_driver);
                }
                if !i.root_dir.is_empty() {
                    kv(ui, "Data root", &i.root_dir);
                }
                kv(
                    ui,
                    "Containers",
                    &format!(
                        "{} ({} running, {} paused, {} stopped)",
                        i.containers,
                        i.containers_running,
                        i.containers_paused,
                        i.containers_stopped
                    ),
                );
                kv(ui, "Images", &i.images.to_string());
            });
    });
}

fn settings_card(ui: &mut Ui, s: &mut Settings) {
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        section(ui, "Settings");
        ui.horizontal(|ui| {
            ui.label("Theme");
            if chip(ui, "Dark", s.theme == ThemeChoice::Dark).clicked() {
                s.theme = ThemeChoice::Dark;
            }
            if chip(ui, "Light", s.theme == ThemeChoice::Light).clicked() {
                s.theme = ThemeChoice::Light;
            }
        });
        ui.add_space(4.0);
        egui::Grid::new("settings")
            .num_columns(2)
            .spacing([16.0, 8.0])
            .show(ui, |ui| {
                ui.label("Refresh every");
                ui.add(
                    egui::Slider::new(&mut s.refresh_secs, 1.0..=10.0)
                        .suffix(" s")
                        .fixed_decimals(0),
                );
                ui.end_row();
                ui.label("Log lines kept");
                ui.add(egui::Slider::new(&mut s.log_max_lines, 1_000..=100_000).logarithmic(true));
                ui.end_row();
                ui.label("Log history on open");
                ui.add(
                    egui::Slider::new(&mut s.log_tail, 50..=5_000)
                        .logarithmic(true)
                        .suffix(" lines"),
                );
                ui.end_row();
                ui.label("Terminal font size");
                ui.add(egui::Slider::new(&mut s.terminal_font_size, 10.0..=20.0).fixed_decimals(0));
                ui.end_row();
            });
        ui.checkbox(&mut s.log_timestamps, "Show timestamps in logs by default");
        widgets::small_muted(ui, "Saved automatically.");
    });
}

fn disk_card(ui: &mut Ui, ctx: &mut Ctx, p: &Pal) {
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            section(ui, "Disk usage");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icons::button(ui, Icon::Refresh, "Measure again", true).clicked() {
                    ctx.core.fetch_disk();
                }
            });
        });
        let Some(d) = ctx.core.disk.clone() else {
            ui.label(RichText::new("Measuring").color(p.muted));
            return;
        };
        let total = d.total().max(1);
        let rows: [(&str, &UsageRow, PruneKind, &str); 4] = [
            (
                "Images",
                &d.images,
                PruneKind::Images { all: true },
                "Remove all unused images?",
            ),
            (
                "Containers",
                &d.containers,
                PruneKind::Containers,
                "Remove all stopped containers?",
            ),
            (
                "Volumes",
                &d.volumes,
                PruneKind::Volumes,
                "Remove unused volumes?",
            ),
            (
                "Build cache",
                &d.build_cache,
                PruneKind::BuildCache,
                "Clear the build cache?",
            ),
        ];
        for (name, row, kind, ask) in rows {
            ui.add_space(4.0);
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
            ui.painter().text(
                pos2(rect.left(), rect.center().y),
                Align2::LEFT_CENTER,
                name,
                FontId::proportional(13.5),
                p.text,
            );
            ui.painter().text(
                pos2(rect.right(), rect.center().y),
                Align2::RIGHT_CENTER,
                format!(
                    "{}  ({} total, {} active)",
                    format::bytes(row.size),
                    row.count,
                    row.active
                ),
                FontId::monospace(12.0),
                p.muted,
            );
            let (b, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
            bar(
                ui.painter(),
                b,
                row.size as f32 / total as f32,
                p.accent,
                p.border.linear_multiply(0.6),
            );
            ui.horizontal(|ui| {
                widgets::small_muted(
                    ui,
                    format!("{} reclaimable", format::bytes(row.reclaimable)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icons::labeled(ui, Icon::Broom, "Prune", row.reclaimable > 0).clicked() {
                        *ctx.confirm = Some(Confirm {
                            title: ask.into(),
                            body: format!(
                                "About {} is freed. This cannot be undone.",
                                format::bytes(row.reclaimable)
                            ),
                            button: "Prune".into(),
                            action: ConfirmAction::Prune(kind),
                        });
                    }
                });
            });
        }
        ui.add_space(8.0);
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Total {}", format::bytes(d.total()))).strong());
            widgets::small_muted(
                ui,
                format!("{} reclaimable", format::bytes(d.total_reclaimable())),
            );
        });
    });
}

/// The engines berth knows about: pick one, add a custom address, remove it again.
pub fn endpoint_list(ui: &mut Ui, ctx: &mut Ctx, st: &mut SystemUi, out: &mut Vec<EndpointAction>) {
    let p = pal_ui(ui);
    for (i, ep) in ctx.core.endpoints.iter().enumerate() {
        let active = ctx.core.active == Some(i);
        let up = ctx.core.reachable.get(&ep.host).copied();
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            let col = match up {
                Some(true) => p.ok,
                Some(false) => p.err,
                None => p.idle,
            };
            ui.painter().circle_filled(r.center(), 4.0, col);
            let resp = ui.selectable_label(active, RichText::new(&ep.label).strong());
            if resp.clicked() && !active {
                out.push(EndpointAction::Select(i));
            }
            ui.label(
                RichText::new(format!("{}  {}", ep.kind_label(), ep.host))
                    .color(p.muted)
                    .small(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ep.source == Source::Custom
                    && icons::button(ui, Icon::Trash, "Remove this address", true).clicked()
                {
                    out.push(EndpointAction::Remove(ep.host.clone()));
                }
                if active {
                    pill(ui, "active", p.accent);
                }
            });
        });
    }
    if ctx.core.endpoints.is_empty() {
        ui.label(RichText::new("No engine found").color(p.muted));
    }
    ui.add_space(6.0);
    widgets::small_muted(
        ui,
        "Add an address: unix:///path.sock, npipe:////./pipe/name, tcp://host:2375, ssh://user@host",
    );
    ui.horizontal(|ui| {
        ui.add_sized(
            [120.0, 26.0],
            egui::TextEdit::singleline(&mut st.new_label).hint_text("Name"),
        );
        let r = ui.add_sized(
            [250.0, 26.0],
            egui::TextEdit::singleline(&mut st.new_host).hint_text("Address"),
        );
        let ok = !st.new_host.trim().is_empty();
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (primary_button(ui, "Add", ok).clicked() || enter) && ok {
            let host = normalize_host(st.new_host.trim());
            let label = if st.new_label.trim().is_empty() {
                host.clone()
            } else {
                st.new_label.trim().to_string()
            };
            out.push(EndpointAction::Add(Endpoint::new(
                &label,
                &host,
                Source::Custom,
            )));
            st.new_label.clear();
            st.new_host.clear();
        }
    });
}
