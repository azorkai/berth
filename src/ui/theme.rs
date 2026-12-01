//! Colors and style. One accent, neutral surfaces, status colors that read in both themes.

use egui::{Color32, FontFamily, FontId, TextStyle};

use crate::model::ContainerState;
use crate::store::ThemeChoice;

#[derive(Clone, Copy)]
pub struct Pal {
    pub bg: Color32,
    pub side: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub err: Color32,
    pub idle: Color32,
    pub term_bg: Color32,
    pub term_fg: Color32,
    pub dark: bool,
}

const DARK: Pal = Pal {
    bg: Color32::from_rgb(17, 19, 22),
    side: Color32::from_rgb(22, 25, 29),
    card: Color32::from_rgb(28, 31, 36),
    card_hover: Color32::from_rgb(37, 41, 48),
    border: Color32::from_rgb(45, 50, 58),
    text: Color32::from_rgb(220, 224, 230),
    muted: Color32::from_rgb(131, 139, 150),
    accent: Color32::from_rgb(52, 190, 170),
    on_accent: Color32::from_rgb(8, 30, 27),
    ok: Color32::from_rgb(76, 190, 120),
    warn: Color32::from_rgb(232, 176, 60),
    err: Color32::from_rgb(235, 90, 88),
    idle: Color32::from_rgb(110, 117, 128),
    term_bg: Color32::from_rgb(12, 13, 16),
    term_fg: Color32::from_rgb(214, 218, 224),
    dark: true,
};

const LIGHT: Pal = Pal {
    bg: Color32::from_rgb(245, 246, 247),
    side: Color32::from_rgb(235, 237, 240),
    card: Color32::from_rgb(255, 255, 255),
    card_hover: Color32::from_rgb(238, 241, 244),
    border: Color32::from_rgb(214, 219, 225),
    text: Color32::from_rgb(30, 34, 40),
    muted: Color32::from_rgb(100, 108, 120),
    accent: Color32::from_rgb(14, 138, 122),
    on_accent: Color32::from_rgb(255, 255, 255),
    ok: Color32::from_rgb(30, 140, 80),
    warn: Color32::from_rgb(176, 120, 0),
    err: Color32::from_rgb(200, 52, 50),
    idle: Color32::from_rgb(130, 138, 150),
    term_bg: Color32::from_rgb(250, 250, 251),
    term_fg: Color32::from_rgb(34, 38, 44),
    dark: false,
};

pub fn pal(dark: bool) -> &'static Pal {
    if dark { &DARK } else { &LIGHT }
}

pub fn pal_ui(ui: &egui::Ui) -> &'static Pal {
    pal(ui.visuals().dark_mode)
}

pub fn state_color(p: &Pal, s: ContainerState) -> Color32 {
    match s {
        ContainerState::Running => p.ok,
        ContainerState::Paused | ContainerState::Restarting => p.warn,
        ContainerState::Dead => p.err,
        ContainerState::Removing => p.warn,
        _ => p.idle,
    }
}

pub fn apply(ctx: &egui::Context, choice: ThemeChoice) {
    let dark = choice == ThemeChoice::Dark;
    ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    let p = pal(dark);
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.panel_fill = p.bg;
        v.window_fill = p.card;
        v.extreme_bg_color = p.term_bg;
        v.faint_bg_color = p.card;
        v.override_text_color = Some(p.text);
        v.hyperlink_color = p.accent;
        v.selection.bg_fill = p.accent.linear_multiply(if dark { 0.35 } else { 0.25 });
        v.selection.stroke.color = p.accent;
        v.window_stroke = egui::Stroke::new(1.0, p.border);
        let r = egui::CornerRadius::same(6);
        v.widgets.noninteractive.corner_radius = r;
        v.widgets.inactive.corner_radius = r;
        v.widgets.hovered.corner_radius = r;
        v.widgets.active.corner_radius = r;
        v.window_corner_radius = egui::CornerRadius::same(10);
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, p.border);
        v.widgets.inactive.bg_fill = p.card_hover;
        v.widgets.inactive.weak_bg_fill = p.card_hover;
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, p.border);
        v.widgets.hovered.weak_bg_fill = p.card_hover;
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, p.accent.linear_multiply(0.7));
        v.widgets.active.bg_stroke = egui::Stroke::new(1.0, p.accent);
        v.text_edit_bg_color = Some(p.term_bg);
        style
            .text_styles
            .insert(TextStyle::Body, FontId::new(13.5, FontFamily::Proportional));
        style.text_styles.insert(
            TextStyle::Button,
            FontId::new(13.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Small,
            FontId::new(11.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Heading,
            FontId::new(22.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Monospace,
            FontId::new(13.0, FontFamily::Monospace),
        );
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 4.0);
    });
}
