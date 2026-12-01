//! Shown while no engine answers: what is wrong and how to start one.

use egui::{RichText, Ui, vec2};

use super::Ctx;
use super::icons::{self, Icon};
use super::system::{EndpointAction, SystemUi, endpoint_list};
use super::theme::pal_ui;
use super::widgets::{card, primary_button};
use crate::core::Conn;
use crate::endpoint;

pub fn show(ui: &mut Ui, ctx: &mut Ctx, st: &mut SystemUi, out: &mut Vec<EndpointAction>) {
    let p = pal_ui(ui);
    let searching = matches!(ctx.core.conn, Conn::Searching | Conn::Connecting);
    let error = match &ctx.core.conn {
        Conn::Down { error, .. } => Some(error.clone()),
        _ => ctx.core.last_error.clone(),
    };
    let ep = ctx
        .core
        .active_endpoint()
        .cloned()
        .or_else(|| ctx.core.endpoints.first().cloned());

    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(36.0);
            let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), egui::Sense::hover());
            icons::paint(ui.painter(), r, Icon::Box, p.muted);
            ui.add_space(10.0);
            if searching && !ctx.core.ever_connected {
                ui.label(RichText::new("Looking for a container engine").size(22.0).strong());
                ui.label(RichText::new("Checking the usual sockets and pipes.").color(p.muted));
            } else {
                ui.label(RichText::new("The container engine is not running").size(22.0).strong());
                ui.label(
                    RichText::new("berth shows what an engine reports; it does not start one. Start your engine and this page connects by itself.")
                        .color(p.muted),
                );
            }
        });
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.add_space(((ui.available_width() - 640.0) / 2.0).max(0.0));
            ui.vertical(|ui| {
                ui.set_width(640.0_f32.min(ui.available_width()));
                if let Some(e) = error {
                    card(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("What the connection said").small().color(p.muted));
                        ui.label(RichText::new(e).monospace().color(p.err));
                        if let Some(s) = ctx.core.retry_in() {
                            ui.label(RichText::new(format!("Trying again in {s} s")).small().color(p.muted));
                        }
                    });
                    ui.add_space(8.0);
                }
                if let Some(ep) = &ep {
                    let hints = endpoint::start_hint(ep, cfg!(windows), cfg!(target_os = "macos"));
                    if !hints.is_empty() {
                        card(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new(format!("How to start it ({})", ep.label)).strong());
                            for h in hints {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new("-").color(p.accent));
                                    ui.label(h);
                                });
                            }
                        });
                        ui.add_space(8.0);
                    }
                }
                card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Engines").strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary_button(ui, "Retry now", true).clicked() {
                                out.push(EndpointAction::Retry);
                            }
                        });
                    });
                    endpoint_list(ui, ctx, st, out);
                });
                ui.add_space(8.0);
                ui.label(
                    RichText::new("A remote engine works too: set DOCKER_HOST (tcp://, ssh://) or add its address above.")
                        .small()
                        .color(p.muted),
                );
            });
        });
    });
}
