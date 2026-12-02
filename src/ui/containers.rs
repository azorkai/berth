//! The container list: compose grouping, search, bulk selection, live CPU and memory.

use std::collections::{BTreeMap, HashMap, HashSet};

use egui::{
    Align2, CornerRadius, FontId, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, pos2,
    vec2,
};

use super::icons::{self, Icon};
use super::theme::{Pal, pal_ui, state_color};
use super::widgets::{self, chip, empty_state, search_box};
use super::{Ctx, DetailTab, Nav, container_confirm};
use crate::format;
use crate::model::{Container, ContainerAction, ContainerState};
use crate::stats::StatsHistory;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StateFilter {
    #[default]
    All,
    Running,
    Stopped,
}

pub struct ContainersUi {
    pub query: String,
    pub filter: StateFilter,
    pub group: bool,
    pub collapsed: HashSet<String>,
    pub selected: HashSet<String>,
}

impl Default for ContainersUi {
    fn default() -> Self {
        Self {
            query: String::new(),
            filter: StateFilter::All,
            group: true,
            collapsed: HashSet::new(),
            selected: HashSet::new(),
        }
    }
}

pub const SEARCH_ID: &str = "berth-container-search";

/// What passes the current filter, in display order.
pub fn visible<'a>(all: &'a [Container], query: &str, filter: StateFilter) -> Vec<&'a Container> {
    let q = query.trim().to_lowercase();
    let mut v: Vec<&Container> = all
        .iter()
        .filter(|c| match filter {
            StateFilter::All => true,
            StateFilter::Running => c.state.is_active() || c.state == ContainerState::Paused,
            StateFilter::Stopped => !(c.state.is_active() || c.state == ContainerState::Paused),
        })
        .filter(|c| {
            q.is_empty()
                || c.name.to_lowercase().contains(&q)
                || c.image.to_lowercase().contains(&q)
                || c.short_id().starts_with(&q)
                || c.project().is_some_and(|p| p.to_lowercase().contains(&q))
                || c.ports.iter().any(|p| p.display().contains(&q))
        })
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

pub enum Row<'a> {
    Header {
        name: &'a str,
        total: usize,
        running: usize,
        ids: Vec<&'a str>,
    },
    Item(&'a Container),
}

/// Compose projects first (alphabetical), loose containers last. Collapsed groups keep only
/// their header.
pub fn build_rows<'a>(
    list: &[&'a Container],
    group: bool,
    collapsed: &HashSet<String>,
) -> Vec<Row<'a>> {
    if !group || !list.iter().any(|c| c.project().is_some()) {
        return list.iter().map(|c| Row::Item(c)).collect();
    }
    let mut by: BTreeMap<&str, Vec<&Container>> = BTreeMap::new();
    let mut loose: Vec<&Container> = Vec::new();
    for c in list {
        match c.project() {
            Some(p) => by.entry(p).or_default().push(c),
            None => loose.push(c),
        }
    }
    let mut rows = Vec::new();
    for (name, items) in by {
        rows.push(Row::Header {
            name,
            total: items.len(),
            running: items.iter().filter(|c| c.state.is_active()).count(),
            ids: items.iter().map(|c| c.id.as_str()).collect(),
        });
        if !collapsed.contains(name) {
            rows.extend(items.into_iter().map(Row::Item));
        }
    }
    if !loose.is_empty() {
        rows.push(Row::Header {
            name: "No compose project",
            total: loose.len(),
            running: loose.iter().filter(|c| c.state.is_active()).count(),
            ids: loose.iter().map(|c| c.id.as_str()).collect(),
        });
        if !collapsed.contains("No compose project") {
            rows.extend(loose.into_iter().map(Row::Item));
        }
    }
    rows
}

enum Act {
    Open(String, DetailTab),
    Toggle(String),
    Run(Vec<String>, ContainerAction),
    Collapse(String),
}

const ITEM_H: f32 = 46.0;
const HEAD_H: f32 = 34.0;
const ACT_W: f32 = 26.0;

pub fn show(ui: &mut Ui, ctx: &mut Ctx, st: &mut ContainersUi) {
    let p = pal_ui(ui);
    st.selected
        .retain(|id| ctx.core.containers.iter().any(|c| &c.id == id));

    // Toolbar.
    ui.horizontal(|ui| {
        let id = egui::Id::unique(SEARCH_ID);
        if ctx.focus_search {
            ui.memory_mut(|m| m.request_focus(id));
        }
        search_box(
            ui,
            id,
            &mut st.query,
            "Search name, image, port, project",
            280.0,
        );
        for (f, label) in [
            (StateFilter::All, "All"),
            (StateFilter::Running, "Running"),
            (StateFilter::Stopped, "Stopped"),
        ] {
            if chip(ui, label, st.filter == f).clicked() {
                st.filter = f;
            }
        }
        ui.add_space(8.0);
        if chip(ui, "Group by project", st.group).clicked() {
            st.group = !st.group;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icons::button(ui, Icon::Refresh, "Refresh now (Ctrl+R)", true).clicked() {
                ctx.core.refresh_soon();
            }
        });
    });
    ui.add_space(6.0);

    let list = visible(&ctx.core.containers, &st.query, st.filter);
    let mut acts: Vec<Act> = Vec::new();

    // Bulk bar.
    if !st.selected.is_empty() {
        let ids: Vec<String> = ctx
            .core
            .containers
            .iter()
            .filter(|c| st.selected.contains(&c.id))
            .map(|c| c.id.clone())
            .collect();
        egui::Frame::new()
            .fill(p.accent.linear_multiply(0.12))
            .stroke(Stroke::new(1.0, p.accent.linear_multiply(0.5)))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{} selected", ids.len())).strong());
                    ui.add_space(8.0);
                    if icons::labeled(ui, Icon::Play, "Start", true).clicked() {
                        acts.push(Act::Run(ids.clone(), ContainerAction::Start));
                    }
                    if icons::labeled(ui, Icon::Stop, "Stop", true).clicked() {
                        acts.push(Act::Run(ids.clone(), ContainerAction::Stop));
                    }
                    if icons::labeled(ui, Icon::Restart, "Restart", true).clicked() {
                        acts.push(Act::Run(ids.clone(), ContainerAction::Restart));
                    }
                    if icons::labeled(ui, Icon::Pause, "Pause", true).clicked() {
                        acts.push(Act::Run(ids.clone(), ContainerAction::Pause));
                    }
                    if icons::labeled(ui, Icon::Trash, "Delete", true).clicked() {
                        *ctx.confirm = Some(container_confirm(
                            ctx.core,
                            ids.clone(),
                            ContainerAction::Remove {
                                force: true,
                                volumes: false,
                            },
                        ));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icons::labeled(ui, Icon::Cross, "Clear", true).clicked() {
                            st.selected.clear();
                        }
                    });
                });
            });
        ui.add_space(6.0);
    }

    if ctx.core.containers.is_empty() && ctx.core.containers_loaded {
        empty_state(
            ui,
            Icon::Box,
            "No containers yet",
            "Create one with `docker run` or `docker compose up` and it shows up here.",
        );
        apply(ctx, st, acts);
        return;
    }
    if list.is_empty() {
        empty_state(
            ui,
            Icon::Search,
            "Nothing matches",
            "Clear the search or change the filter.",
        );
        apply(ctx, st, acts);
        return;
    }

    // Column header with select-all.
    let w = ui.available_width();
    let (hr, _) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
    let cols = Cols::new(w);
    {
        let all_selected = list.iter().all(|c| st.selected.contains(&c.id));
        let cb = Rect::from_center_size(pos2(hr.left() + 22.0, hr.center().y), vec2(14.0, 14.0));
        let r = ui.interact(
            cb.expand(4.0),
            ui.scope_id().with("sel_all"),
            Sense::click(),
        );
        paint_checkbox(ui, cb, all_selected, r.hovered(), p);
        if r.clicked() {
            if all_selected {
                for c in &list {
                    st.selected.remove(&c.id);
                }
            } else {
                st.selected.extend(list.iter().map(|c| c.id.clone()));
            }
        }
        let f = FontId::proportional(11.0);
        for (x, t) in [
            (cols.name, "NAME"),
            (cols.ports, "PORTS"),
            (cols.status, "STATUS"),
            (cols.cpu, "CPU"),
            (cols.mem, "MEMORY"),
        ] {
            if x > 0.0 {
                ui.painter().text(
                    pos2(hr.left() + x, hr.center().y),
                    Align2::LEFT_CENTER,
                    t,
                    f.clone(),
                    p.muted,
                );
            }
        }
    }

    let rows = build_rows(&list, st.group, &st.collapsed);
    let stats_arc = ctx.core.stats.clone();
    let store = stats_arc.lock().unwrap_or_else(|e| e.into_inner());
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut y = 0.0;
            for row in &rows {
                let h = match row {
                    Row::Header { .. } => HEAD_H,
                    Row::Item(_) => ITEM_H,
                };
                if y + h < viewport.top() - 2.0 || y > viewport.bottom() + 2.0 {
                    ui.add_space(h);
                } else {
                    match row {
                        Row::Header {
                            name,
                            total,
                            running,
                            ids,
                        } => header_row(
                            ui,
                            p,
                            name,
                            *total,
                            *running,
                            ids,
                            st.collapsed.contains(*name),
                            &mut acts,
                        ),
                        Row::Item(c) => item_row(
                            ui,
                            p,
                            c,
                            store.get(&c.id),
                            &cols,
                            st.selected.contains(&c.id),
                            st.group && c.project().is_some(),
                            &mut acts,
                        ),
                    }
                }
                y += h;
            }
        });
    drop(store);
    apply(ctx, st, acts);
}

fn apply(ctx: &mut Ctx, st: &mut ContainersUi, acts: Vec<Act>) {
    for a in acts {
        match a {
            Act::Open(id, tab) => ctx.nav.push(Nav::Container { id, tab }),
            Act::Toggle(id) => {
                if !st.selected.remove(&id) {
                    st.selected.insert(id);
                }
            }
            Act::Collapse(name) => {
                if !st.collapsed.remove(&name) {
                    st.collapsed.insert(name);
                }
            }
            Act::Run(ids, action) => {
                if matches!(
                    action,
                    ContainerAction::Remove { .. } | ContainerAction::Kill
                ) {
                    *ctx.confirm = Some(container_confirm(ctx.core, ids, action));
                } else {
                    ctx.core.container_action(ids, action);
                }
            }
        }
    }
}

struct Cols {
    name: f32,
    ports: f32,
    status: f32,
    cpu: f32,
    mem: f32,
    spark: bool,
}

impl Cols {
    fn new(w: f32) -> Self {
        let left = 56.0;
        let avail = (w - left - 150.0).max(300.0);
        let narrow = w < 820.0;
        if narrow {
            Self {
                name: left,
                ports: 0.0,
                status: left + avail * 0.55,
                cpu: left + avail * 0.80,
                mem: 0.0,
                spark: false,
            }
        } else {
            Self {
                name: left,
                ports: left + avail * 0.32,
                status: left + avail * 0.52,
                cpu: left + avail * 0.70,
                mem: left + avail * 0.86,
                spark: true,
            }
        }
    }
}

fn paint_checkbox(ui: &Ui, rect: Rect, on: bool, hover: bool, p: &Pal) {
    let fill = if on {
        p.accent
    } else {
        egui::Color32::TRANSPARENT
    };
    let stroke = if on || hover {
        p.accent
    } else {
        p.muted.linear_multiply(0.7)
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(3),
        fill,
        Stroke::new(1.2, stroke),
        StrokeKind::Inside,
    );
    if on {
        icons::paint(ui.painter(), rect.shrink(1.0), Icon::Check, p.on_accent);
    }
}

#[allow(clippy::too_many_arguments)]
fn header_row(
    ui: &mut Ui,
    p: &Pal,
    name: &str,
    total: usize,
    running: usize,
    ids: &[&str],
    collapsed: bool,
    acts: &mut Vec<Act>,
) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, HEAD_H), Sense::hover());
    let id = ui.scope_id().with(("grp", name));
    let r = ui.interact(rect, id, Sense::click());
    let hov = ui.rect_contains_pointer(rect);
    ui.painter().rect_filled(
        rect.shrink2(vec2(0.0, 2.0)),
        CornerRadius::same(6),
        if hov { p.card_hover } else { p.card },
    );
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(rect.left() + 22.0, rect.center().y), vec2(14.0, 14.0)),
        if collapsed {
            Icon::ChevronRight
        } else {
            Icon::ChevronDown
        },
        p.muted,
    );
    let font = FontId::proportional(13.5);
    let galley = ui.painter().layout_no_wrap(name.to_string(), font, p.text);
    let nx = rect.left() + 42.0;
    ui.painter().galley(
        pos2(nx, rect.center().y - galley.size().y / 2.0),
        galley.clone(),
        p.text,
    );
    ui.painter().text(
        pos2(nx + galley.size().x + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        format!("{running} of {total} running"),
        FontId::proportional(12.0),
        p.muted,
    );
    if r.clicked() {
        acts.push(Act::Collapse(name.to_string()));
    }
    // Group actions.
    let mut x = rect.right() - 8.0;
    let ids_owned: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
    for (icon, tip, action) in [
        (Icon::Restart, "Restart all", ContainerAction::Restart),
        (Icon::Stop, "Stop all", ContainerAction::Stop),
        (Icon::Play, "Start all", ContainerAction::Start),
    ] {
        let b = Rect::from_center_size(pos2(x - ACT_W / 2.0, rect.center().y), vec2(ACT_W, ACT_W));
        x -= ACT_W + 2.0;
        let br = ui.interact(b, id.with(tip), Sense::click());
        icons::paint_button(ui, b, &br, icon, true, None);
        if br.on_hover_text(tip).clicked() {
            acts.push(Act::Run(ids_owned.clone(), action));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn item_row(
    ui: &mut Ui,
    p: &Pal,
    c: &Container,
    hist: Option<&StatsHistory>,
    cols: &Cols,
    selected: bool,
    indent: bool,
    acts: &mut Vec<Act>,
) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, ITEM_H), Sense::hover());
    let id = ui.scope_id().with(("c", &c.id));
    let row = ui.interact(rect, id, Sense::click());
    let hov = ui.rect_contains_pointer(rect);
    if selected {
        ui.painter().rect_filled(
            rect.shrink2(vec2(0.0, 1.0)),
            CornerRadius::same(6),
            p.accent.linear_multiply(0.1),
        );
    } else if hov {
        ui.painter().rect_filled(
            rect.shrink2(vec2(0.0, 1.0)),
            CornerRadius::same(6),
            p.card_hover.linear_multiply(0.7),
        );
    }
    let cy = rect.center().y;
    let left = rect.left();

    let cb = Rect::from_center_size(pos2(left + 22.0, cy), vec2(14.0, 14.0));
    let cbr = ui.interact(cb.expand(5.0), id.with("cb"), Sense::click());
    paint_checkbox(ui, cb, selected, cbr.hovered(), p);

    let ind = if indent { 12.0 } else { 0.0 };
    let sc = state_color(p, c.state);
    ui.painter()
        .circle_filled(pos2(left + 42.0 + ind, cy), 4.0, sc);
    if c.state == ContainerState::Paused {
        ui.painter().circle_stroke(
            pos2(left + 42.0 + ind, cy),
            6.0,
            Stroke::new(1.0, sc.linear_multiply(0.5)),
        );
    }

    let clip = ui.painter().with_clip_rect(rect);
    let name_x = left + cols.name + ind;
    let name_w = (if cols.ports > 0.0 {
        cols.ports
    } else {
        cols.status
    }) - cols.name
        - ind
        - 8.0;
    let title = match c.service() {
        Some(s) if c.name != s && indent => c.name.clone(),
        _ => c.name.clone(),
    };
    text_fit(
        &clip,
        pos2(name_x, cy - 8.0),
        &title,
        FontId::proportional(13.5),
        p.text,
        name_w,
    );
    text_fit(
        &clip,
        pos2(name_x, cy + 9.0),
        &c.image,
        FontId::proportional(11.5),
        p.muted,
        name_w,
    );

    if cols.ports > 0.0 {
        // The same port bound on several addresses reads as one entry in the compact form.
        let mut ports: Vec<String> = Vec::new();
        for s in c.ports.iter().map(|p| p.short()) {
            if !ports.contains(&s) {
                ports.push(s);
            }
        }
        let txt = match ports.len() {
            0 => String::new(),
            1 | 2 => ports.join("  "),
            n => format!("{}  +{}", ports[..2].join("  "), n - 2),
        };
        let ports_w = cols.status - cols.ports - 8.0;
        text_fit(
            &clip,
            pos2(left + cols.ports, cy),
            &txt,
            FontId::monospace(11.5),
            p.muted,
            ports_w,
        );
        if !c.ports.is_empty() {
            let tip_rect = Rect::from_min_size(
                pos2(left + cols.ports, rect.top()),
                vec2(ports_w, rect.height()),
            );
            let full: Vec<String> = c.ports.iter().map(|p| p.display()).collect();
            ui.interact(tip_rect, id.with("ports"), Sense::hover())
                .on_hover_text(full.join("\n"));
        }
    }
    let healthy = c.is_healthy();
    let status_color = match healthy {
        Some(false) => p.err,
        _ => p.muted,
    };
    text_fit(
        &clip,
        pos2(left + cols.status, cy),
        &c.status,
        FontId::proportional(12.0),
        status_color,
        cols.cpu - cols.status - 8.0,
    );

    if c.state.is_active()
        && let Some(s) = hist.and_then(|h| h.last)
    {
        let cpu_txt = format!("{:.1}%", s.cpu_percent);
        ui.painter().text(
            pos2(left + cols.cpu, cy),
            Align2::LEFT_CENTER,
            cpu_txt,
            FontId::monospace(12.0),
            if s.cpu_percent < 0.05 {
                p.muted
            } else {
                p.text
            },
        );
        if cols.spark
            && let Some(h) = hist
        {
            let sr = Rect::from_min_size(
                pos2(left + cols.cpu + 52.0, cy - 9.0),
                vec2((cols.mem - cols.cpu - 64.0).clamp(0.0, 70.0), 18.0),
            );
            widgets::sparkline(&clip, sr, &h.cpu.points, p.accent, None);
        }
        if cols.mem > 0.0 {
            ui.painter().text(
                pos2(left + cols.mem, cy),
                Align2::LEFT_CENTER,
                format::bytes(s.mem_usage),
                FontId::monospace(12.0),
                p.text,
            );
        }
    }

    // Row actions, right aligned.
    let x = std::cell::Cell::new(rect.right() - 8.0);
    let slot = |ui: &mut Ui, icon: Icon, tip: &str, hover: Option<egui::Color32>| -> bool {
        let b = Rect::from_center_size(pos2(x.get() - ACT_W / 2.0, cy), vec2(ACT_W, ACT_W));
        x.set(x.get() - (ACT_W + 2.0));
        let r = ui.interact(b, id.with(tip), Sense::click());
        icons::paint_button(ui, b, &r, icon, true, hover);
        r.on_hover_text(tip).clicked()
    };
    let one = vec![c.id.clone()];
    if slot(ui, Icon::Trash, "Delete", Some(p.err)) {
        acts.push(Act::Run(
            one.clone(),
            ContainerAction::Remove {
                force: c.state.can_stop(),
                volumes: false,
            },
        ));
    }
    if c.state.is_active() || c.state == ContainerState::Paused {
        if slot(ui, Icon::Terminal, "Terminal", None) && c.state.is_active() {
            acts.push(Act::Open(c.id.clone(), DetailTab::Terminal));
        }
    } else {
        x.set(x.get() - (ACT_W + 2.0));
    }
    if slot(ui, Icon::Logs, "Logs", None) {
        acts.push(Act::Open(c.id.clone(), DetailTab::Logs));
    }
    match c.state {
        ContainerState::Running | ContainerState::Restarting => {
            if slot(ui, Icon::Restart, "Restart", None) {
                acts.push(Act::Run(one.clone(), ContainerAction::Restart));
            }
            if slot(ui, Icon::Stop, "Stop", None) {
                acts.push(Act::Run(one.clone(), ContainerAction::Stop));
            }
        }
        ContainerState::Paused => {
            if slot(ui, Icon::Play, "Unpause", None) {
                acts.push(Act::Run(one.clone(), ContainerAction::Unpause));
            }
        }
        _ => {
            if slot(ui, Icon::Play, "Start", None) {
                acts.push(Act::Run(one.clone(), ContainerAction::Start));
            }
        }
    }

    if cbr.clicked() {
        acts.push(Act::Toggle(c.id.clone()));
    } else if row.clicked() && !ui_pointer_on_actions(ui, rect, x.get()) {
        acts.push(Act::Open(c.id.clone(), DetailTab::Overview));
    }
    ui.painter().line_segment(
        [
            pos2(rect.left() + 8.0, rect.bottom() - 0.5),
            pos2(rect.right() - 8.0, rect.bottom() - 0.5),
        ],
        Stroke::new(1.0, p.border.linear_multiply(0.35)),
    );
}

/// True when the pointer is over the action strip at the right of the row (their own
/// click handlers deal with it).
fn ui_pointer_on_actions(ui: &Ui, rect: Rect, strip_left: f32) -> bool {
    ui.input(|i| i.pointer.interact_pos())
        .is_some_and(|pos| rect.contains(pos) && pos.x >= strip_left)
}

/// Single-line text clipped with an ellipsis to `max_w`.
pub fn text_fit(
    painter: &egui::Painter,
    pos: egui::Pos2,
    text: &str,
    font: FontId,
    color: egui::Color32,
    max_w: f32,
) {
    if max_w <= 4.0 || text.is_empty() {
        return;
    }
    let g = painter.layout_no_wrap(text.to_string(), font.clone(), color);
    if g.size().x <= max_w {
        painter.galley(pos2(pos.x, pos.y - g.size().y / 2.0), g, color);
        return;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping {
        max_width: max_w,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let g = painter.layout_job(job);
    painter.galley(pos2(pos.x, pos.y - g.size().y / 2.0), g, color);
}

/// Counts per state for tests and the sidebar badge.
pub fn state_counts(list: &[Container]) -> HashMap<ContainerState, usize> {
    let mut m = HashMap::new();
    for c in list {
        *m.entry(c.state).or_insert(0) += 1;
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(name: &str, project: Option<&str>, state: ContainerState) -> Container {
        let mut labels = std::collections::BTreeMap::new();
        if let Some(p) = project {
            labels.insert(
                crate::model::COMPOSE_PROJECT_LABEL.to_string(),
                p.to_string(),
            );
        }
        Container {
            id: format!("id-{name}-0123456789"),
            name: name.into(),
            image: "img:1".into(),
            state,
            labels,
            ..Default::default()
        }
    }

    #[test]
    fn filters_by_state_and_text() {
        let all = vec![
            c("web", Some("shop"), ContainerState::Running),
            c("db", Some("shop"), ContainerState::Exited),
            c("redis", None, ContainerState::Paused),
        ];
        assert_eq!(visible(&all, "", StateFilter::All).len(), 3);
        // Paused counts as "running" (it still holds memory).
        assert_eq!(visible(&all, "", StateFilter::Running).len(), 2);
        assert_eq!(visible(&all, "", StateFilter::Stopped).len(), 1);
        assert_eq!(visible(&all, "SHOP", StateFilter::All).len(), 2);
        assert_eq!(visible(&all, "red", StateFilter::All)[0].name, "redis");
        assert!(visible(&all, "nope", StateFilter::All).is_empty());
    }

    #[test]
    fn groups_projects_then_loose_containers() {
        let all = vec![
            c("web", Some("shop"), ContainerState::Running),
            c("db", Some("shop"), ContainerState::Exited),
            c("alone", None, ContainerState::Running),
            c("job", Some("batch"), ContainerState::Running),
        ];
        let list = visible(&all, "", StateFilter::All);
        let rows = build_rows(&list, true, &HashSet::new());
        let shape: Vec<String> = rows
            .iter()
            .map(|r| match r {
                Row::Header {
                    name,
                    total,
                    running,
                    ..
                } => format!("H:{name}:{running}/{total}"),
                Row::Item(c) => format!("I:{}", c.name),
            })
            .collect();
        assert_eq!(
            shape,
            vec![
                "H:batch:1/1",
                "I:job",
                "H:shop:1/2",
                "I:db",
                "I:web",
                "H:No compose project:1/1",
                "I:alone"
            ]
        );
        let mut collapsed = HashSet::new();
        collapsed.insert("shop".to_string());
        let rows = build_rows(&list, true, &collapsed);
        assert_eq!(rows.len(), 5);
        // Grouping off, or nothing to group: a flat list.
        assert_eq!(build_rows(&list, false, &HashSet::new()).len(), 4);
        let flat = vec![c("a", None, ContainerState::Running)];
        let l = visible(&flat, "", StateFilter::All);
        assert!(matches!(
            build_rows(&l, true, &HashSet::new())[0],
            Row::Item(_)
        ));
    }

    #[test]
    fn counts_states() {
        let all = vec![
            c("a", None, ContainerState::Running),
            c("b", None, ContainerState::Running),
        ];
        assert_eq!(state_counts(&all)[&ContainerState::Running], 2);
    }
}
