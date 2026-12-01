//! The application shell: sidebar, status bar, page routing, shortcuts, dialogs.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::{Align2, CornerRadius, FontId, Key, Modifiers, RichText, Sense, Stroke, Ui, pos2, vec2};
use tokio::runtime::Handle;

use crate::core::{Conn, Connector, Core, Wants};
use crate::endpoint::Endpoint;
use crate::model::ContainerAction;
use crate::store::{self, Config, ThemeChoice};
use crate::sysinfo;
use crate::ui::containers::ContainersUi;
use crate::ui::detail::DetailUi;
use crate::ui::home::HomeUi;
use crate::ui::resources::ResourcesUi;
use crate::ui::system::{EndpointAction, SystemUi};
use crate::ui::theme::{self, pal_ui};
use crate::ui::widgets::{danger_button, kv};
use crate::ui::{Confirm, ConfirmAction, Ctx, DetailTab, Nav, Page, container_confirm, icons};
use crate::worker::Repaint;

const SIDEBAR_W: f32 = 176.0;

pub struct App {
    pub core: Core,
    pub cfg: Config,
    cfg_path: Option<PathBuf>,
    saved_json: String,
    pub page: Page,
    pub detail: Option<DetailUi>,
    pub containers_ui: ContainersUi,
    pub home_ui: HomeUi,
    pub resources_ui: ResourcesUi,
    pub system_ui: SystemUi,
    pub confirm: Option<Confirm>,
    pub help: bool,
    themed: Option<ThemeChoice>,
    ram: Option<u64>,
    ram_at: Option<Instant>,
    terminal_focused: bool,
    started: bool,
}

impl App {
    pub fn new(
        repaint: Repaint,
        handle: Handle,
        connector: Connector,
        cfg: Config,
        cfg_path: Option<PathBuf>,
        endpoints: Vec<Endpoint>,
    ) -> Self {
        let mut core = Core::new(handle, repaint, connector);
        core.refresh_every = Duration::from_secs_f32(cfg.settings.refresh_secs.clamp(1.0, 30.0));
        core.set_endpoints(endpoints);
        let saved_json = serde_json::to_string(&cfg).unwrap_or_default();
        Self {
            core,
            cfg,
            cfg_path,
            saved_json,
            page: Page::Home,
            detail: None,
            containers_ui: ContainersUi {
                group: true,
                ..Default::default()
            },
            home_ui: HomeUi::default(),
            resources_ui: ResourcesUi::default(),
            system_ui: SystemUi::default(),
            confirm: None,
            help: false,
            themed: None,
            ram: None,
            ram_at: None,
            terminal_focused: false,
            started: false,
        }
    }

    /// Everything the engine list shows: discovered engines plus the ones added by hand.
    pub fn all_endpoints(&self, discovered: &[Endpoint]) -> Vec<Endpoint> {
        let mut v = discovered.to_vec();
        for c in &self.cfg.custom_endpoints {
            if !v.iter().any(|e| e.host == c.host) {
                v.push(c.clone());
            }
        }
        v
    }

    /// One frame: drive the core, then draw.
    pub fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if !self.started {
            self.started = true;
            let last = self.cfg.last_endpoint.clone();
            self.core.start_probe(last.as_deref());
        }
        if self.themed != Some(self.cfg.settings.theme) {
            theme::apply(&ctx, self.cfg.settings.theme);
            self.themed = Some(self.cfg.settings.theme);
        }
        self.core.poll();
        let wants = Wants {
            images: matches!(self.page, Page::Images | Page::Home),
            volumes: self.page == Page::Volumes,
            networks: self.page == Page::Networks,
            info: matches!(self.page, Page::Home | Page::System),
        };
        self.core.tick(wants);
        if self
            .ram_at
            .is_none_or(|t| t.elapsed() > Duration::from_secs(2))
        {
            self.ram = sysinfo::working_set_bytes();
            self.ram_at = Some(Instant::now());
        }

        let mut navs: Vec<Nav> = Vec::new();
        let mut eps: Vec<EndpointAction> = Vec::new();
        let focus_search = self.shortcuts(&ctx, &mut navs);

        let p = *pal_ui(ui);
        let settings = self.cfg.settings.clone();
        let connected = self.core.is_connected();
        let page = self.page;

        egui::Panel::left("sidebar")
            .exact_size(SIDEBAR_W)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(p.side)
                    .inner_margin(egui::Margin::symmetric(10, 12)),
            )
            .show(ui, |ui| {
                self.sidebar(ui, &mut navs, &mut eps);
            });
        egui::Panel::bottom("status")
            .frame(
                egui::Frame::new()
                    .fill(p.side)
                    .inner_margin(egui::Margin::symmetric(12, 5))
                    .stroke(Stroke::new(1.0, p.border)),
            )
            .show(ui, |ui| self.status_bar(ui));

        let mut terminal_focus = false;
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(p.bg)
                    .inner_margin(egui::Margin::symmetric(18, 14)),
            )
            .show(ui, |ui| {
                let mut cx = Ctx {
                    core: &mut self.core,
                    settings: &settings,
                    confirm: &mut self.confirm,
                    nav: &mut navs,
                    focus_search,
                    shortcuts: !self.terminal_focused,
                };
                if !connected {
                    crate::ui::offline::show(ui, &mut cx, &mut self.system_ui, &mut eps);
                    return;
                }
                match (page, self.detail.as_mut()) {
                    (Page::Containers, Some(d)) => {
                        crate::ui::detail::show(ui, &mut cx, d);
                        terminal_focus = d.term.focused && d.tab == DetailTab::Terminal;
                    }
                    _ => {
                        page_title(ui, &p, &mut cx, page);
                        match page {
                            Page::Home => crate::ui::home::show(ui, &mut cx, &mut self.home_ui),
                            Page::Containers => {
                                crate::ui::containers::show(ui, &mut cx, &mut self.containers_ui)
                            }
                            Page::Images => {
                                crate::ui::resources::images(ui, &mut cx, &mut self.resources_ui)
                            }
                            Page::Volumes => {
                                crate::ui::resources::volumes(ui, &mut cx, &mut self.resources_ui)
                            }
                            Page::Networks => {
                                crate::ui::resources::networks(ui, &mut cx, &mut self.resources_ui)
                            }
                            Page::System => crate::ui::system::show(
                                ui,
                                &mut cx,
                                &mut self.system_ui,
                                &mut self.cfg.settings,
                                &mut eps,
                            ),
                        }
                    }
                }
            });
        self.terminal_focused = terminal_focus;

        self.toasts(&ctx, &p);
        self.dialogs(&ctx, &p);
        for n in navs {
            self.apply_nav(n);
        }
        for e in eps {
            self.apply_endpoint(e);
        }
        self.persist(&ctx);
        ctx.request_repaint_after(self.core.next_wake());
    }

    // ---- navigation and actions -------------------------------------------------------------

    fn apply_nav(&mut self, nav: Nav) {
        match nav {
            Nav::Page(p) => {
                self.page = p;
                self.detail = None;
            }
            Nav::Container { id, tab } => {
                self.page = Page::Containers;
                self.detail = Some(DetailUi::new(&id, tab, self.cfg.settings.log_timestamps));
            }
            Nav::CloseDetail => self.detail = None,
        }
    }

    fn apply_confirm(&mut self, c: Confirm) {
        match c.action {
            ConfirmAction::Containers(ids, action) => self.core.container_action(ids, action),
            ConfirmAction::RemoveImage { id, force } => self.core.remove_image(id, force),
            ConfirmAction::RemoveVolume(name) => self.core.remove_volume(name, false),
            ConfirmAction::RemoveNetwork { id, name } => self.core.remove_network(id, name),
            ConfirmAction::Prune(kind) => self.core.prune(kind),
        }
    }

    fn apply_endpoint(&mut self, a: EndpointAction) {
        match a {
            EndpointAction::Select(i) => {
                if let Some(ep) = self.core.endpoints.get(i) {
                    self.cfg.last_endpoint = Some(ep.host.clone());
                }
                self.detail = None;
                self.core.select(i);
            }
            EndpointAction::Add(ep) => {
                let host = ep.host.clone();
                self.cfg.add_custom(ep.clone());
                let mut eps = self.core.endpoints.clone();
                if !eps.iter().any(|e| e.host == host) {
                    eps.push(ep);
                }
                self.core.set_endpoints(eps);
                if let Some(i) = self.core.endpoints.iter().position(|e| e.host == host) {
                    self.cfg.last_endpoint = Some(host);
                    self.core.select(i);
                }
            }
            EndpointAction::Remove(host) => {
                self.cfg.remove_custom(&host);
                let eps: Vec<Endpoint> = self
                    .core
                    .endpoints
                    .iter()
                    .filter(|e| e.host != host)
                    .cloned()
                    .collect();
                self.core.set_endpoints(eps);
            }
            EndpointAction::Retry => {
                if let Conn::Down { retry_at, .. } = &mut self.core.conn {
                    *retry_at = Instant::now();
                } else {
                    self.core.start_probe(None);
                }
            }
        }
    }

    /// Saves the config once it settled (not while a slider is being dragged).
    fn persist(&mut self, ctx: &egui::Context) {
        self.core.refresh_every =
            Duration::from_secs_f32(self.cfg.settings.refresh_secs.clamp(1.0, 30.0));
        let json = serde_json::to_string(&self.cfg).unwrap_or_default();
        if json == self.saved_json || ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        if let Some(path) = &self.cfg_path
            && let Err(e) = store::save_to(path, &self.cfg)
        {
            self.core
                .toast(format!("Could not save settings: {e}"), true);
        }
        self.saved_json = json;
    }

    // ---- shortcuts ---------------------------------------------------------------------------

    /// Returns true when Ctrl+F asked the page to focus its search box.
    fn shortcuts(&mut self, ctx: &egui::Context, navs: &mut Vec<Nav>) -> bool {
        let typing = ctx.memory(|m| m.focused().is_some());
        let mut focus_search = false;
        let in_terminal = self.terminal_focused;
        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::COMMAND, Key::Num1) {
                navs.push(Nav::Page(Page::Home));
            }
            for (n, key) in [
                (1usize, Key::Num2),
                (2, Key::Num3),
                (3, Key::Num4),
                (4, Key::Num5),
                (5, Key::Num6),
            ] {
                if i.consume_key(Modifiers::COMMAND, key) {
                    navs.push(Nav::Page(Page::ALL[n]));
                }
            }
            if !in_terminal {
                if i.consume_key(Modifiers::COMMAND, Key::F) {
                    focus_search = true;
                }
                if i.consume_key(Modifiers::COMMAND, Key::R) {
                    self.core.refresh_soon();
                }
                if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::L) {
                    self.cfg.settings.theme = match self.cfg.settings.theme {
                        ThemeChoice::Dark => ThemeChoice::Light,
                        ThemeChoice::Light => ThemeChoice::Dark,
                    };
                }
                if i.consume_key(Modifiers::NONE, Key::F1) {
                    self.help = !self.help;
                }
            }
        });
        if self.help && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.help = false;
            return focus_search;
        }
        if self.confirm.is_none() && !typing && !in_terminal {
            if ctx.input(|i| i.key_pressed(Key::Escape)) && self.detail.is_some() {
                navs.push(Nav::CloseDetail);
            }
            if ctx.input(|i| i.key_pressed(Key::Delete)) && self.page == Page::Containers {
                let ids: Vec<String> = match &self.detail {
                    Some(d) => vec![d.id.clone()],
                    None => self.containers_ui.selected.iter().cloned().collect(),
                };
                if !ids.is_empty() {
                    self.confirm = Some(container_confirm(
                        &self.core,
                        ids,
                        ContainerAction::Remove {
                            force: true,
                            volumes: false,
                        },
                    ));
                }
            }
        }
        focus_search
    }

    // ---- chrome ------------------------------------------------------------------------------

    fn sidebar(&mut self, ui: &mut Ui, navs: &mut Vec<Nav>, eps: &mut Vec<EndpointAction>) {
        let p = *pal_ui(ui);
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
            crate::icon::paint_mark(ui.painter(), r, p.accent, p.side);
            ui.label(RichText::new("berth").size(18.0).strong());
        });
        ui.add_space(14.0);
        let running = self.core.counts().running;
        for (n, page) in Page::ALL.iter().enumerate() {
            let active = self.page == *page;
            let (rect, resp) =
                ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
            if active {
                ui.painter().rect_filled(
                    rect,
                    CornerRadius::same(7),
                    p.accent.linear_multiply(0.14),
                );
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(
                        rect.left_top() + vec2(0.0, 7.0),
                        vec2(3.0, rect.height() - 14.0),
                    ),
                    CornerRadius::same(2),
                    p.accent,
                );
            } else if resp.hovered() {
                ui.painter().rect_filled(
                    rect,
                    CornerRadius::same(7),
                    p.card_hover.linear_multiply(0.8),
                );
            }
            let col = if active { p.accent } else { p.text };
            icons::paint(
                ui.painter(),
                egui::Rect::from_center_size(
                    pos2(rect.left() + 20.0, rect.center().y),
                    vec2(16.0, 16.0),
                ),
                page.icon(),
                col,
            );
            ui.painter().text(
                pos2(rect.left() + 38.0, rect.center().y),
                Align2::LEFT_CENTER,
                page.title(),
                FontId::proportional(14.0),
                col,
            );
            if *page == Page::Containers && running > 0 {
                ui.painter().text(
                    pos2(rect.right() - 10.0, rect.center().y),
                    Align2::RIGHT_CENTER,
                    running.to_string(),
                    FontId::monospace(12.0),
                    p.ok,
                );
            }
            if resp.on_hover_text(format!("Ctrl+{}", n + 1)).clicked() {
                navs.push(Nav::Page(*page));
            }
        }

        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            if self.core.endpoints.len() > 1 {
                let cur = self.core.active.unwrap_or(0);
                let label = self
                    .core
                    .endpoints
                    .get(cur)
                    .map(|e| e.label.clone())
                    .unwrap_or_default();
                egui::ComboBox::from_id_salt("engine-switch")
                    .selected_text(label)
                    .width(ui.available_width() - 8.0)
                    .show_ui(ui, |ui| {
                        for (i, e) in self.core.endpoints.iter().enumerate() {
                            let up = match self.core.reachable.get(&e.host) {
                                Some(true) => " (running)",
                                Some(false) => " (not running)",
                                None => "",
                            };
                            if ui
                                .selectable_label(i == cur, format!("{}{up}", e.label))
                                .clicked()
                                && i != cur
                            {
                                eps.push(EndpointAction::Select(i));
                            }
                        }
                    });
                ui.label(RichText::new("Engine").small().color(p.muted));
            }
            ui.add_space(4.0);
            if ui
                .add(
                    egui::Label::new(RichText::new("Shortcuts  F1").small().color(p.muted))
                        .sense(Sense::click()),
                )
                .clicked()
            {
                self.help = true;
            }
        });
    }

    fn status_bar(&self, ui: &mut Ui) {
        let p = *pal_ui(ui);
        ui.horizontal(|ui| {
            let (col, text) = match &self.core.conn {
                Conn::Connected => {
                    let name = self
                        .core
                        .info
                        .as_ref()
                        .map(|i| format!("{} {}", i.engine_name, i.version))
                        .unwrap_or_else(|| "Connected".into());
                    let ep = self
                        .core
                        .active_endpoint()
                        .map(|e| e.label.clone())
                        .unwrap_or_default();
                    (p.ok, format!("{name}  on  {ep}"))
                }
                Conn::Down { attempts, .. } => {
                    (p.err, format!("Engine not reachable (attempt {attempts})"))
                }
                _ => (p.warn, "Connecting".to_string()),
            };
            let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.0, col);
            ui.label(RichText::new(text).small().color(p.muted));
            if self.core.busy > 0 {
                ui.label(RichText::new("Working").small().color(p.accent));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(b) = self.ram {
                    ui.label(
                        RichText::new(format!("berth uses {}", crate::format::bytes(b)))
                            .small()
                            .color(p.muted),
                    );
                }
            });
        });
    }

    fn toasts(&mut self, ctx: &egui::Context, p: &theme::Pal) {
        if self.core.toasts.is_empty() {
            return;
        }
        egui::Area::new(egui::Id::unique("toasts"))
            .anchor(Align2::RIGHT_BOTTOM, vec2(-16.0, -40.0))
            .order(egui::Order::Foreground)
            .interactable(false)
            .show(ctx, |ui| {
                for t in self.core.toasts.iter().rev().take(4) {
                    egui::Frame::new()
                        .fill(p.card)
                        .stroke(Stroke::new(
                            1.0,
                            if t.error {
                                p.err
                            } else {
                                p.accent.linear_multiply(0.7)
                            },
                        ))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_max_width(380.0);
                            ui.label(RichText::new(&t.text).color(if t.error {
                                p.err
                            } else {
                                p.text
                            }));
                        });
                    ui.add_space(4.0);
                }
            });
    }

    fn dialogs(&mut self, ctx: &egui::Context, p: &theme::Pal) {
        if let Some(c) = self.confirm.clone() {
            let mut result: Option<bool> = None;
            let modal = egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(RichText::new(&c.title).size(17.0).strong());
                if !c.body.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new(&c.body).color(p.muted));
                }
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if danger_button(ui, &c.button).clicked() {
                        result = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        result = Some(false);
                    }
                });
            });
            if modal.should_close() && result.is_none() {
                result = Some(false);
            }
            match result {
                Some(true) => {
                    self.confirm = None;
                    self.apply_confirm(c);
                }
                Some(false) => self.confirm = None,
                None => {}
            }
        }
        if self.help {
            let modal = egui::Modal::new(egui::Id::unique("help")).show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(RichText::new("Keyboard shortcuts").size(17.0).strong());
                ui.add_space(8.0);
                egui::Grid::new("keys")
                    .num_columns(2)
                    .spacing([20.0, 6.0])
                    .show(ui, |ui| {
                        for (k, v) in [
                            (
                                "Ctrl+1 ... Ctrl+6",
                                "Home, Containers, Images, Volumes, Networks, System",
                            ),
                            ("Ctrl+F", "Focus the search box of this page"),
                            ("Ctrl+R", "Refresh now"),
                            ("Ctrl+Shift+L", "Switch light and dark theme"),
                            ("Esc", "Close the container detail"),
                            ("Delete", "Delete the selected containers (asks first)"),
                            ("F1", "This list"),
                            (
                                "Terminal tab",
                                "Every key goes to the shell; Ctrl+1 ... Ctrl+6 still switch pages",
                            ),
                        ] {
                            kv(ui, k, v);
                        }
                    });
            });
            if modal.should_close() {
                self.help = false;
            }
        }
    }
}

fn page_title(ui: &mut Ui, p: &theme::Pal, cx: &mut Ctx, page: Page) {
    let sub = match page {
        Page::Home => "What is running right now".to_string(),
        Page::Containers => {
            let c = cx.core.counts();
            format!("{} running, {} stopped", c.running, c.paused + c.stopped)
        }
        Page::Images => format!("{} images", cx.core.images.len()),
        Page::Volumes => format!("{} volumes", cx.core.volumes.len()),
        Page::Networks => format!("{} networks", cx.core.networks.len()),
        Page::System => "Engine, disk and settings".to_string(),
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new(page.title()).size(22.0).strong());
        ui.add_space(8.0);
        ui.label(RichText::new(sub).color(p.muted));
    });
    ui.add_space(8.0);
}
