//! Images, volumes and networks: simple tables with create / pull / delete.

use egui::{Align2, CornerRadius, FontId, RichText, ScrollArea, Sense, Stroke, Ui, pos2, vec2};

use super::containers::text_fit;
use super::icons::{self, Icon};
use super::theme::{Pal, pal_ui};
use super::widgets::{self, chip, empty_state, pill, primary_button, search_box};
use super::{Confirm, ConfirmAction, Ctx};
use crate::format;
use crate::model::{Image, Network, PruneKind, Volume};

const ROW_H: f32 = 40.0;

#[derive(Default)]
pub struct ResourcesUi {
    pub pull_ref: String,
    pub image_query: String,
    pub volume_query: String,
    pub volume_name: String,
    pub network_query: String,
    pub network_name: String,
    pub network_driver: String,
    asked_disk: bool,
}

pub const IMAGE_SEARCH_ID: &str = "berth-image-search";
pub const VOLUME_SEARCH_ID: &str = "berth-volume-search";
pub const NETWORK_SEARCH_ID: &str = "berth-network-search";

/// Column x-offsets for a table `w` wide: fractions of the space left of the action strip.
fn offsets(w: f32, fr: &[f32], action_w: f32) -> Vec<f32> {
    let avail = (w - 20.0 - action_w).max(200.0);
    let mut x = 16.0;
    let mut out = Vec::new();
    for f in fr {
        out.push(x);
        x += avail * f;
    }
    out
}

fn head(ui: &mut Ui, p: &Pal, xs: &[f32], titles: &[&str]) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    for (x, t) in xs.iter().zip(titles) {
        ui.painter().text(
            pos2(r.left() + x, r.center().y),
            Align2::LEFT_CENTER,
            t.to_uppercase(),
            FontId::proportional(11.0),
            p.muted,
        );
    }
}

fn row_bg(ui: &mut Ui, p: &Pal, id: impl std::hash::Hash) -> (egui::Rect, bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
    let _ = id;
    let hov = ui.rect_contains_pointer(rect);
    if hov {
        ui.painter().rect_filled(
            rect.shrink2(vec2(0.0, 1.0)),
            CornerRadius::same(6),
            p.card_hover.linear_multiply(0.7),
        );
    }
    ui.painter().line_segment(
        [
            pos2(rect.left() + 8.0, rect.bottom() - 0.5),
            pos2(rect.right() - 8.0, rect.bottom() - 0.5),
        ],
        Stroke::new(1.0, p.border.linear_multiply(0.35)),
    );
    (rect, hov)
}

fn trash(ui: &mut Ui, rect: egui::Rect, id: egui::Id, p: &Pal, enabled: bool, tip: &str) -> bool {
    let b =
        egui::Rect::from_center_size(pos2(rect.right() - 22.0, rect.center().y), vec2(26.0, 26.0));
    let r = ui.interact(b, id, Sense::click());
    icons::paint_button(ui, b, &r, Icon::Trash, enabled, Some(p.err));
    let clicked = r.on_hover_text(tip).clicked();
    clicked && enabled
}

// ---------------------------------------------------------------------------------------------
// Images
// ---------------------------------------------------------------------------------------------

pub fn images(ui: &mut Ui, ctx: &mut Ctx, st: &mut ResourcesUi) {
    let p = pal_ui(ui);
    let mut pull = false;
    ui.horizontal(|ui| {
        let r = ui.add_sized(
            [300.0, 28.0],
            egui::TextEdit::singleline(&mut st.pull_ref).hint_text("Image to pull, e.g. nginx:1.27"),
        );
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            pull = true;
        }
        if primary_button(ui, "Pull", !st.pull_ref.trim().is_empty()).clicked() {
            pull = true;
        }
        ui.add_space(8.0);
        let sid = egui::Id::unique(IMAGE_SEARCH_ID);
        if ctx.focus_search {
            ui.memory_mut(|m| m.request_focus(sid));
        }
        search_box(ui, sid, &mut st.image_query, "Search images", 220.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icons::labeled(ui, Icon::Broom, "Prune unused", true).clicked() {
                *ctx.confirm = Some(Confirm {
                    title: "Remove all unused images?".into(),
                    body: "Every image no container uses is deleted, tagged or not. They can be pulled again.".into(),
                    button: "Prune".into(),
                    action: ConfirmAction::Prune(PruneKind::Images { all: true }),
                });
            }
            if icons::labeled(ui, Icon::Broom, "Prune dangling", true).clicked() {
                *ctx.confirm = Some(Confirm {
                    title: "Remove dangling images?".into(),
                    body: "Untagged leftovers of old builds are deleted.".into(),
                    button: "Prune".into(),
                    action: ConfirmAction::Prune(PruneKind::Images { all: false }),
                });
            }
        });
    });
    if pull {
        let r = std::mem::take(&mut st.pull_ref);
        ctx.core.pull(&r);
    }
    ui.add_space(6.0);

    // Pulls in progress or just finished.
    let mut dismiss = false;
    for state in ctx.core.pulls.clone() {
        let Ok(s) = state.lock() else { continue };
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(&s.reference).strong());
                let (txt, col) = if let Some(e) = &s.error {
                    (e.clone(), p.err)
                } else if s.done {
                    ("Done".to_string(), p.ok)
                } else {
                    (s.status.clone(), p.muted)
                };
                ui.label(RichText::new(txt).color(col).small());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !s.is_active() && icons::button(ui, Icon::Cross, "Dismiss", true).clicked() {
                        dismiss = true;
                    }
                    let done = s.layers.iter().filter(|l| l.complete).count();
                    ui.label(
                        RichText::new(format!("{done}/{} layers", s.layers.len()))
                            .color(p.muted)
                            .small(),
                    );
                });
            });
            ui.add(
                egui::ProgressBar::new(s.progress())
                    .desired_height(8.0)
                    .fill(if s.error.is_some() { p.err } else { p.accent }),
            );
        });
        ui.add_space(4.0);
    }
    if dismiss {
        ctx.core.dismiss_finished_pulls();
    }

    if ctx.core.images.is_empty() && ctx.core.images_loaded {
        empty_state(
            ui,
            Icon::Layers,
            "No images",
            "Pull one above, or build with `docker build`.",
        );
        return;
    }
    let q = st.image_query.trim().to_lowercase();
    let used = ctx.core.images_in_use();
    let mut rows: Vec<&Image> = ctx
        .core
        .images
        .iter()
        .filter(|i| {
            q.is_empty()
                || i.repo_tags.iter().any(|t| t.to_lowercase().contains(&q))
                || i.short_id().starts_with(&q)
        })
        .collect();
    rows.sort_by_key(|a| a.display_name());
    let w = ui.available_width();
    let xs = offsets(w, &[0.42, 0.14, 0.14, 0.14, 0.16], 48.0);
    head(ui, p, &xs, &["Image", "ID", "Size", "Created", "Usage"]);
    let now = format::now_unix();
    let mut remove: Option<(String, String)> = None;
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_rows(ui, ROW_H, rows.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for i in range {
                let img = rows[i];
                let (rect, _) = row_bg(ui, p, &img.id);
                let clip = ui.painter().with_clip_rect(rect);
                let cy = rect.center().y;
                let name = img.display_name();
                let extra = img.repo_tags.len().saturating_sub(1);
                let title_col = if img.is_dangling() { p.muted } else { p.text };
                text_fit(
                    &clip,
                    pos2(rect.left() + xs[0], cy - 8.0),
                    &name,
                    FontId::proportional(13.5),
                    title_col,
                    xs[1] - xs[0] - 8.0,
                );
                if extra > 0 {
                    text_fit(
                        &clip,
                        pos2(rect.left() + xs[0], cy + 9.0),
                        &format!("+{extra} more tag{}", if extra == 1 { "" } else { "s" }),
                        FontId::proportional(11.5),
                        p.muted,
                        xs[1] - xs[0] - 8.0,
                    );
                }
                ui.painter().text(
                    pos2(rect.left() + xs[1], cy),
                    Align2::LEFT_CENTER,
                    img.short_id(),
                    FontId::monospace(12.0),
                    p.muted,
                );
                ui.painter().text(
                    pos2(rect.left() + xs[2], cy),
                    Align2::LEFT_CENTER,
                    format::bytes(img.size),
                    FontId::monospace(12.0),
                    p.text,
                );
                ui.painter().text(
                    pos2(rect.left() + xs[3], cy),
                    Align2::LEFT_CENTER,
                    format!("{} ago", format::age(now, img.created)),
                    FontId::proportional(12.0),
                    p.muted,
                );
                let in_use = used.contains(img.id.as_str());
                let pill_rect = egui::Rect::from_min_size(
                    pos2(rect.left() + xs[4], cy - 10.0),
                    vec2(80.0, 20.0),
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(pill_rect), |ui| {
                    if in_use {
                        pill(ui, "in use", p.ok);
                    } else if img.is_dangling() {
                        pill(ui, "dangling", p.warn);
                    } else {
                        pill(ui, "unused", p.idle);
                    }
                });
                if trash(
                    ui,
                    rect,
                    ui.scope_id().with(("img", &img.id)),
                    p,
                    true,
                    "Delete image",
                ) {
                    remove = Some((img.id.clone(), name.clone()));
                }
            }
        });
    if let Some((id, name)) = remove {
        *ctx.confirm = Some(Confirm {
            title: format!("Delete image {name}?"),
            body: "An image used by a container cannot be deleted; remove that container first."
                .into(),
            button: "Delete".into(),
            action: ConfirmAction::RemoveImage { id, force: false },
        });
    }
}

// ---------------------------------------------------------------------------------------------
// Volumes
// ---------------------------------------------------------------------------------------------

pub fn volumes(ui: &mut Ui, ctx: &mut Ctx, st: &mut ResourcesUi) {
    let p = pal_ui(ui);
    if !st.asked_disk && ctx.core.disk.is_none() && ctx.core.is_connected() {
        st.asked_disk = true;
        ctx.core.fetch_disk();
    }
    let mut create = false;
    ui.horizontal(|ui| {
        let r = ui.add_sized(
            [220.0, 28.0],
            egui::TextEdit::singleline(&mut st.volume_name).hint_text("New volume name"),
        );
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            create = true;
        }
        if primary_button(ui, "Create", !st.volume_name.trim().is_empty()).clicked() {
            create = true;
        }
        ui.add_space(8.0);
        let sid = egui::Id::unique(VOLUME_SEARCH_ID);
        if ctx.focus_search {
            ui.memory_mut(|m| m.request_focus(sid));
        }
        search_box(ui, sid, &mut st.volume_query, "Search volumes", 220.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icons::labeled(ui, Icon::Broom, "Prune unused", true).clicked() {
                *ctx.confirm = Some(Confirm {
                    title: "Remove unused volumes?".into(),
                    body: "Anonymous volumes no container uses are deleted along with their data. Named volumes are kept.".into(),
                    button: "Prune".into(),
                    action: ConfirmAction::Prune(PruneKind::Volumes),
                });
            }
        });
    });
    if create {
        let n = std::mem::take(&mut st.volume_name);
        ctx.core.create_volume(n.trim().to_string());
    }
    ui.add_space(6.0);
    if ctx.core.volumes.is_empty() && ctx.core.volumes_loaded {
        empty_state(
            ui,
            Icon::Cylinder,
            "No volumes",
            "Create one above or let a container create it.",
        );
        return;
    }
    let q = st.volume_query.trim().to_lowercase();
    let rows: Vec<&Volume> = ctx
        .core
        .volumes
        .iter()
        .filter(|v| q.is_empty() || v.name.to_lowercase().contains(&q))
        .collect();
    let xs = offsets(ui.available_width(), &[0.36, 0.12, 0.14, 0.38], 48.0);
    head(ui, p, &xs, &["Name", "Driver", "Size", "Used by"]);
    let mut remove: Option<String> = None;
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_rows(ui, ROW_H, rows.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for i in range {
                let v = rows[i];
                let (rect, _) = row_bg(ui, p, &v.name);
                let clip = ui.painter().with_clip_rect(rect);
                let cy = rect.center().y;
                text_fit(
                    &clip,
                    pos2(rect.left() + xs[0], cy),
                    &v.name,
                    FontId::proportional(13.5),
                    p.text,
                    xs[1] - xs[0] - 8.0,
                );
                ui.painter().text(
                    pos2(rect.left() + xs[1], cy),
                    Align2::LEFT_CENTER,
                    &v.driver,
                    FontId::proportional(12.0),
                    p.muted,
                );
                let size = v.size.map(format::bytes).unwrap_or_else(|| "n/a".into());
                ui.painter().text(
                    pos2(rect.left() + xs[2], cy),
                    Align2::LEFT_CENTER,
                    size,
                    FontId::monospace(12.0),
                    p.text,
                );
                let users = ctx.core.volume_users(&v.name);
                let (txt, col) = if users.is_empty() {
                    ("not in use".to_string(), p.muted)
                } else {
                    (users.join(", "), p.text)
                };
                text_fit(
                    &clip,
                    pos2(rect.left() + xs[3], cy),
                    &txt,
                    FontId::proportional(12.0),
                    col,
                    rect.right() - rect.left() - xs[3] - 56.0,
                );
                if trash(
                    ui,
                    rect,
                    ui.scope_id().with(("vol", &v.name)),
                    p,
                    true,
                    "Delete volume",
                ) {
                    remove = Some(v.name.clone());
                }
            }
        });
    if let Some(name) = remove {
        let users = ctx.core.volume_users(&name).len();
        *ctx.confirm = Some(Confirm {
            title: format!("Delete volume {name}?"),
            body: if users > 0 {
                "A container still uses it, so the engine will refuse. Remove that container first."
                    .into()
            } else {
                "All data in the volume is deleted. This cannot be undone.".into()
            },
            button: "Delete".into(),
            action: ConfirmAction::RemoveVolume(name),
        });
    }
}

// ---------------------------------------------------------------------------------------------
// Networks
// ---------------------------------------------------------------------------------------------

pub fn networks(ui: &mut Ui, ctx: &mut Ctx, st: &mut ResourcesUi) {
    let p = pal_ui(ui);
    let mut create = false;
    ui.horizontal(|ui| {
        let r = ui.add_sized(
            [200.0, 28.0],
            egui::TextEdit::singleline(&mut st.network_name).hint_text("New network name"),
        );
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            create = true;
        }
        for d in ["bridge", "overlay", "macvlan"] {
            let sel = if st.network_driver.is_empty() { "bridge" } else { st.network_driver.as_str() } == d;
            if chip(ui, d, sel).clicked() {
                st.network_driver = d.to_string();
            }
        }
        if primary_button(ui, "Create", !st.network_name.trim().is_empty()).clicked() {
            create = true;
        }
        ui.add_space(8.0);
        let sid = egui::Id::unique(NETWORK_SEARCH_ID);
        if ctx.focus_search {
            ui.memory_mut(|m| m.request_focus(sid));
        }
        search_box(ui, sid, &mut st.network_query, "Search networks", 200.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icons::labeled(ui, Icon::Broom, "Prune unused", true).clicked() {
                *ctx.confirm = Some(Confirm {
                    title: "Remove unused networks?".into(),
                    body: "Networks no container is attached to are deleted. The built-in networks stay.".into(),
                    button: "Prune".into(),
                    action: ConfirmAction::Prune(PruneKind::Networks),
                });
            }
        });
    });
    if create {
        let n = std::mem::take(&mut st.network_name);
        let d = if st.network_driver.is_empty() {
            "bridge".to_string()
        } else {
            st.network_driver.clone()
        };
        ctx.core.create_network(n.trim().to_string(), d);
    }
    ui.add_space(6.0);
    if ctx.core.networks.is_empty() && ctx.core.networks_loaded {
        empty_state(ui, Icon::Network, "No networks", "Create one above.");
        return;
    }
    let q = st.network_query.trim().to_lowercase();
    let rows: Vec<&Network> = ctx
        .core
        .networks
        .iter()
        .filter(|n| {
            q.is_empty()
                || n.name.to_lowercase().contains(&q)
                || n.driver.to_lowercase().contains(&q)
        })
        .collect();
    let xs = offsets(ui.available_width(), &[0.26, 0.10, 0.10, 0.22, 0.32], 48.0);
    head(
        ui,
        p,
        &xs,
        &["Name", "Driver", "Scope", "Subnet", "Used by"],
    );
    let mut remove: Option<(String, String)> = None;
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_rows(ui, ROW_H, rows.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for i in range {
                let n = rows[i];
                let (rect, _) = row_bg(ui, p, &n.id);
                let clip = ui.painter().with_clip_rect(rect);
                let cy = rect.center().y;
                text_fit(
                    &clip,
                    pos2(rect.left() + xs[0], cy),
                    &n.name,
                    FontId::proportional(13.5),
                    p.text,
                    xs[1] - xs[0] - 8.0,
                );
                ui.painter().text(
                    pos2(rect.left() + xs[1], cy),
                    Align2::LEFT_CENTER,
                    &n.driver,
                    FontId::proportional(12.0),
                    p.muted,
                );
                ui.painter().text(
                    pos2(rect.left() + xs[2], cy),
                    Align2::LEFT_CENTER,
                    &n.scope,
                    FontId::proportional(12.0),
                    p.muted,
                );
                text_fit(
                    &clip,
                    pos2(rect.left() + xs[3], cy),
                    &n.subnets.join(", "),
                    FontId::monospace(12.0),
                    p.text,
                    xs[4] - xs[3] - 8.0,
                );
                let users = ctx.core.network_users(&n.name);
                let (txt, col) = if users.is_empty() {
                    ("not in use".to_string(), p.muted)
                } else {
                    (users.join(", "), p.text)
                };
                text_fit(
                    &clip,
                    pos2(rect.left() + xs[4], cy),
                    &txt,
                    FontId::proportional(12.0),
                    col,
                    rect.width() - xs[4] - 56.0,
                );
                if trash(
                    ui,
                    rect,
                    ui.scope_id().with(("net", &n.id)),
                    p,
                    !n.is_builtin(),
                    if n.is_builtin() {
                        "Built-in network"
                    } else {
                        "Delete network"
                    },
                ) {
                    remove = Some((n.id.clone(), n.name.clone()));
                }
            }
        });
    if let Some((id, name)) = remove {
        *ctx.confirm = Some(Confirm {
            title: format!("Delete network {name}?"),
            body: "Containers must be disconnected first.".into(),
            button: "Delete".into(),
            action: ConfirmAction::RemoveNetwork { id, name },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_offsets_grow_and_fit() {
        let xs = offsets(1000.0, &[0.4, 0.2, 0.4], 48.0);
        assert_eq!(xs.len(), 3);
        assert!(xs[0] < xs[1] && xs[1] < xs[2]);
        assert!(xs[2] < 1000.0 - 48.0);
        // A tiny window still gets usable columns.
        let xs = offsets(100.0, &[0.5, 0.5], 48.0);
        assert!(xs[1] - xs[0] >= 90.0);
    }
}
