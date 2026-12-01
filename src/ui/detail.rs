//! One container: overview with live charts, logs, terminal and inspect.

use egui::{RichText, ScrollArea, Sense, Ui, vec2};

use super::icons::{self, Icon};
use super::inspect::{self, Inspect};
use super::logs_view::{self, LogsUi};
use super::terminal_view::{self, TermUi};
use super::theme::{pal_ui, state_color};
use super::widgets::{self, card, chart, empty_state, kv, pill, search_box, tab_bar};
use super::{Ctx, DetailTab, Nav, container_confirm};
use crate::format;
use crate::model::{Container, ContainerAction, ContainerState};

const SUBTABS: [&str; 6] = [
    "Environment",
    "Mounts",
    "Networks",
    "Labels",
    "Ports",
    "JSON",
];

pub struct DetailUi {
    pub id: String,
    pub tab: DetailTab,
    pub logs: LogsUi,
    pub term: TermUi,
    sub: usize,
    query: String,
    parsed: Option<(String, Inspect)>,
    last_state: Option<ContainerState>,
}

impl DetailUi {
    pub fn new(id: &str, tab: DetailTab, log_timestamps: bool) -> Self {
        Self {
            id: id.to_string(),
            tab,
            logs: LogsUi::new(log_timestamps),
            term: TermUi::default(),
            sub: 0,
            query: String::new(),
            parsed: None,
            last_state: None,
        }
    }
}

pub fn show(ui: &mut Ui, ctx: &mut Ctx, st: &mut DetailUi) {
    let p = pal_ui(ui);
    let Some(c) = ctx.core.containers.iter().find(|c| c.id == st.id).cloned() else {
        if ctx.core.containers_loaded {
            empty_state(
                ui,
                Icon::Box,
                "This container is gone",
                "It was removed. Go back to the list.",
            );
            ui.vertical_centered(|ui| {
                if icons::labeled(ui, Icon::Back, "Back to containers", true).clicked() {
                    ctx.nav.push(Nav::CloseDetail);
                }
            });
        }
        return;
    };

    // The inspect document is cached; fetch it on first sight and whenever the state changes.
    if st.last_state != Some(c.state) {
        st.last_state = Some(c.state);
        ctx.core.fetch_inspect(&c.id);
    }

    header(ui, ctx, &c);
    ui.add_space(6.0);
    let mut sel = DetailTab::ALL
        .iter()
        .position(|t| *t == st.tab)
        .unwrap_or(0);
    let titles: Vec<&str> = DetailTab::ALL.iter().map(|t| t.title()).collect();
    if tab_bar(ui, &titles, &mut sel) {
        st.tab = DetailTab::ALL[sel];
    }
    ui.separator();
    ui.add_space(2.0);

    match st.tab {
        DetailTab::Overview => overview(ui, ctx, st, &c),
        DetailTab::Logs => logs_view::show(ui, ctx, &mut st.logs, &c.id),
        DetailTab::Terminal => {
            if c.state.is_active() {
                terminal_view::show(ui, ctx, &mut st.term, &c.id);
            } else {
                st.term.focused = false;
                empty_state(
                    ui,
                    Icon::Terminal,
                    "The container is not running",
                    "Start it to open a shell inside.",
                );
            }
        }
        DetailTab::Inspect => inspect_tab(ui, ctx, st, &c),
    }
    let _ = p;
}

fn header(ui: &mut Ui, ctx: &mut Ctx, c: &Container) {
    let p = pal_ui(ui);
    ui.horizontal(|ui| {
        if icons::button(ui, Icon::Back, "Back (Esc)", true).clicked() {
            ctx.nav.push(Nav::CloseDetail);
        }
        let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
        ui.painter()
            .circle_filled(r.center(), 5.0, state_color(p, c.state));
        ui.label(RichText::new(&c.name).size(20.0).strong());
        pill(ui, c.state.label(), state_color(p, c.state));
        if let Some(h) = c.is_healthy() {
            pill(
                ui,
                if h { "healthy" } else { "unhealthy" },
                if h { p.ok } else { p.err },
            );
        }
        ui.label(RichText::new(c.short_id()).monospace().color(p.muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let one = vec![c.id.clone()];
            if icons::labeled(ui, Icon::Trash, "Delete", true).clicked() {
                *ctx.confirm = Some(container_confirm(
                    ctx.core,
                    one.clone(),
                    ContainerAction::Remove {
                        force: c.state.can_stop(),
                        volumes: false,
                    },
                ));
            }
            match c.state {
                ContainerState::Paused
                    if icons::labeled(ui, Icon::Play, "Unpause", true).clicked() =>
                {
                    ctx.core
                        .container_action(one.clone(), ContainerAction::Unpause);
                }
                s if s.is_active() && icons::labeled(ui, Icon::Pause, "Pause", true).clicked() => {
                    ctx.core
                        .container_action(one.clone(), ContainerAction::Pause);
                }
                _ => {}
            }
            if c.state.can_stop() && icons::labeled(ui, Icon::Restart, "Restart", true).clicked() {
                ctx.core
                    .container_action(one.clone(), ContainerAction::Restart);
            }
            if c.state.can_stop() {
                if icons::labeled(ui, Icon::Stop, "Stop", true).clicked() {
                    ctx.core
                        .container_action(one.clone(), ContainerAction::Stop);
                }
            } else if icons::labeled(ui, Icon::Play, "Start", true).clicked() {
                ctx.core
                    .container_action(one.clone(), ContainerAction::Start);
            }
        });
    });
}

fn overview(ui: &mut Ui, ctx: &mut Ctx, st: &mut DetailUi, c: &Container) {
    let p = pal_ui(ui);
    let parsed = parsed(ctx, st, c);
    let hist = ctx
        .core
        .stats
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&c.id)
        .cloned();
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let wide = ui.available_width() > 860.0;
            let draw_facts = |ui: &mut Ui| {
                card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    widgets::section(ui, "Details");
                    egui::Grid::new("facts")
                        .num_columns(2)
                        .spacing([16.0, 6.0])
                        .show(ui, |ui| {
                            kv(ui, "ID", &c.id);
                            kv(ui, "Image", &c.image);
                            kv(ui, "Status", &c.status);
                            kv(
                                ui,
                                "Created",
                                &format!("{} ago", format::age(format::now_unix(), c.created)),
                            );
                            if !c.command.is_empty() {
                                kv(ui, "Command", &c.command);
                            }
                            if let Some(proj) = c.project() {
                                let svc = c.service().unwrap_or("");
                                kv(ui, "Compose", &format!("{proj} / {svc}"));
                            }
                            if !c.networks.is_empty() {
                                kv(ui, "Networks", &c.networks.join(", "));
                            }
                            if !c.ports.is_empty() {
                                let ports: Vec<String> =
                                    c.ports.iter().map(|p| p.display()).collect();
                                kv(ui, "Ports", &ports.join("\n"));
                            }
                            if !c.mounts.is_empty() {
                                let m: Vec<String> = c
                                    .mounts
                                    .iter()
                                    .map(|m| {
                                        let src = m.name.as_deref().unwrap_or(&m.source);
                                        format!(
                                            "{src} -> {}{}",
                                            m.destination,
                                            if m.read_only { " (ro)" } else { "" }
                                        )
                                    })
                                    .collect();
                                kv(ui, "Mounts", &m.join("\n"));
                            }
                            if let Some(i) = &parsed {
                                for (k, v) in &i.facts {
                                    if matches!(k.as_str(), "Image") {
                                        continue;
                                    }
                                    kv(ui, k, v);
                                }
                            }
                        });
                });
            };
            let draw_charts = |ui: &mut Ui| {
                let Some(h) = &hist else {
                    card(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let msg = if c.state.is_active() {
                            "Waiting for the first sample"
                        } else {
                            "Live CPU, memory and network charts appear while the container runs."
                        };
                        ui.label(RichText::new(msg).color(p.muted));
                    });
                    return;
                };
                let s = h.last.unwrap_or_default();
                ui.columns(2, |cols| {
                    chart(
                        &mut cols[0],
                        "CPU",
                        &format!("{:.1}%", s.cpu_percent),
                        &h.cpu.points,
                        p.accent,
                        &format!("peak {:.1}%", h.cpu.max()),
                        None,
                        90.0,
                    );
                    chart(
                        &mut cols[1],
                        "Memory",
                        &format!(
                            "{} of {}",
                            format::bytes(s.mem_usage),
                            format::bytes(s.mem_limit)
                        ),
                        &h.mem.points,
                        p.warn,
                        &format!("{:.0}%", s.mem_percent()),
                        Some(s.mem_limit as f32).filter(|l| *l > 0.0),
                        90.0,
                    );
                });
                ui.add_space(8.0);
                ui.columns(2, |cols| {
                    chart(
                        &mut cols[0],
                        "Network in",
                        &format!("{}/s", format::bytes(h.net_rx_rate.last() as u64)),
                        &h.net_rx_rate.points,
                        p.ok,
                        &format!("total {}", format::bytes(s.net_rx)),
                        None,
                        70.0,
                    );
                    chart(
                        &mut cols[1],
                        "Network out",
                        &format!("{}/s", format::bytes(h.net_tx_rate.last() as u64)),
                        &h.net_tx_rate.points,
                        p.err.linear_multiply(0.9),
                        &format!("total {}", format::bytes(s.net_tx)),
                        None,
                        70.0,
                    );
                });
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!(
                        "Disk read {}   written {}   processes {}",
                        format::bytes(s.block_read),
                        format::bytes(s.block_write),
                        s.pids
                    ))
                    .color(p.muted)
                    .small(),
                );
            };
            if wide {
                ui.columns(2, |cols| {
                    draw_facts(&mut cols[0]);
                    draw_charts(&mut cols[1]);
                });
            } else {
                draw_charts(ui);
                ui.add_space(8.0);
                draw_facts(ui);
            }
        });
}

/// The parsed inspect document, rebuilt only when a new document arrived.
fn parsed(ctx: &Ctx, st: &mut DetailUi, c: &Container) -> Option<Inspect> {
    let doc = ctx.core.inspect.get(&c.id)?.as_ref().ok()?;
    let key = format!(
        "{}:{}",
        c.id,
        doc.get("State").map(|s| s.to_string()).unwrap_or_default()
    );
    if st.parsed.as_ref().map(|(k, _)| k) != Some(&key) {
        st.parsed = Some((key, inspect::parse(doc)));
    }
    st.parsed.as_ref().map(|(_, i)| i.clone())
}

fn inspect_tab(ui: &mut Ui, ctx: &mut Ctx, st: &mut DetailUi, c: &Container) {
    let p = pal_ui(ui);
    match ctx.core.inspect.get(&c.id) {
        None => {
            ui.label(RichText::new("Loading").color(p.muted));
            return;
        }
        Some(Err(e)) => {
            ui.label(RichText::new(format!("Could not inspect: {e}")).color(p.err));
            if icons::labeled(ui, Icon::Refresh, "Retry", true).clicked() {
                ctx.core.fetch_inspect(&c.id);
            }
            return;
        }
        Some(Ok(_)) => {}
    }
    let Some(info) = parsed(ctx, st, c) else {
        return;
    };
    let mut sub = st.sub;
    ui.horizontal(|ui| {
        let id = egui::Id::unique("berth-inspect-search");
        if ctx.focus_search {
            ui.memory_mut(|m| m.request_focus(id));
        }
        search_box(ui, id, &mut st.query, "Search this view", 260.0);
        ui.add_space(8.0);
        tab_bar(ui, &SUBTABS, &mut sub);
    });
    st.sub = sub;
    ui.add_space(4.0);
    let q = st.query.clone();
    match sub {
        0 => pairs_table(
            ui,
            &inspect::filter_pairs(&info.env, &q),
            "No environment variables",
        ),
        3 => pairs_table(ui, &inspect::filter_pairs(&info.labels, &q), "No labels"),
        4 => pairs_table(ui, &inspect::filter_pairs(&info.ports, &q), "No ports"),
        1 => {
            let rows: Vec<_> = info
                .mounts
                .iter()
                .filter(|m| matches_any(&q, &[&m.kind, &m.source, &m.destination, &m.mode]))
                .collect();
            if rows.is_empty() {
                widgets::muted(ui, "No mounts");
            }
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Grid::new("mounts")
                        .striped(true)
                        .spacing([18.0, 6.0])
                        .show(ui, |ui| {
                            for h in ["Type", "Source", "Destination", "Mode"] {
                                ui.label(RichText::new(h).color(p.muted).small());
                            }
                            ui.end_row();
                            for m in rows {
                                ui.label(&m.kind);
                                ui.label(RichText::new(&m.source).monospace());
                                ui.label(RichText::new(&m.destination).monospace());
                                ui.label(&m.mode);
                                ui.end_row();
                            }
                        });
                });
        }
        2 => {
            let rows: Vec<_> = info
                .networks
                .iter()
                .filter(|n| matches_any(&q, &[&n.name, &n.ip, &n.gateway, &n.mac, &n.aliases]))
                .collect();
            if rows.is_empty() {
                widgets::muted(ui, "No networks");
            }
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Grid::new("nets")
                        .striped(true)
                        .spacing([18.0, 6.0])
                        .show(ui, |ui| {
                            for h in ["Network", "IP address", "Gateway", "MAC", "Aliases"] {
                                ui.label(RichText::new(h).color(p.muted).small());
                            }
                            ui.end_row();
                            for n in rows {
                                ui.label(&n.name);
                                ui.label(RichText::new(&n.ip).monospace());
                                ui.label(RichText::new(&n.gateway).monospace());
                                ui.label(RichText::new(&n.mac).monospace());
                                ui.label(&n.aliases);
                                ui.end_row();
                            }
                        });
                });
        }
        _ => {
            let lines = inspect::filter_lines(&info.pretty, &q);
            ui.horizontal(|ui| {
                if icons::labeled(ui, Icon::Copy, "Copy JSON", true).clicked() {
                    ui.ctx().copy_text(info.pretty.clone());
                    ctx.core.toast("Inspect JSON copied", false);
                }
                widgets::small_muted(ui, format!("{} lines", lines.len()));
            });
            let font = egui::TextStyle::Monospace.resolve(ui.style());
            let row_h = ui.fonts_mut(|f| f.row_height(&font)) + 1.0;
            egui::Frame::new()
                .fill(p.term_bg)
                .stroke(egui::Stroke::new(1.0, p.border))
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    ScrollArea::both().auto_shrink([false, false]).show_rows(
                        ui,
                        row_h,
                        lines.len(),
                        |ui, range| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            for i in range {
                                let (n, l) = lines[i];
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!("{n:>4}")).monospace().color(p.muted),
                                    );
                                    ui.add(
                                        egui::Label::new(RichText::new(l).monospace())
                                            .wrap_mode(egui::TextWrapMode::Extend),
                                    );
                                });
                            }
                        },
                    );
                });
        }
    }
}

fn matches_any(q: &str, fields: &[&str]) -> bool {
    let q = q.trim().to_lowercase();
    q.is_empty() || fields.iter().any(|f| f.to_lowercase().contains(&q))
}

fn pairs_table(ui: &mut Ui, rows: &[&(String, String)], empty: &str) {
    let p = pal_ui(ui);
    if rows.is_empty() {
        widgets::muted(ui, empty);
        return;
    }
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Grid::new(("pairs", empty))
                .striped(true)
                .spacing([18.0, 6.0])
                .show(ui, |ui| {
                    for (k, v) in rows {
                        ui.label(RichText::new(k).monospace().color(p.accent));
                        ui.add(egui::Label::new(RichText::new(v).monospace()).wrap());
                        ui.end_row();
                    }
                });
        });
}
