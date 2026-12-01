//! The log viewer: follow, filter, ANSI colors, copy.

use egui::text::{LayoutJob, TextFormat};
use egui::{FontId, RichText, ScrollArea, Stroke, Ui};

use super::Ctx;
use super::icons::{self, Icon};
use super::theme::{Pal, pal_ui};
use super::widgets::{chip, search_box};
use crate::ansi;
use crate::logs::{LogFilter, LogLine, short_time};
use crate::model::LogOptions;
use crate::session::LogStatus;

pub struct LogsUi {
    pub query: String,
    pub follow: bool,
    pub timestamps: bool,
    filter: LogFilter,
    /// Container the filter state belongs to.
    for_id: String,
}

impl LogsUi {
    pub fn new(timestamps: bool) -> Self {
        Self {
            query: String::new(),
            follow: true,
            timestamps,
            filter: LogFilter::default(),
            for_id: String::new(),
        }
    }
}

pub const SEARCH_ID: &str = "berth-log-search";

pub fn show(ui: &mut Ui, ctx: &mut Ctx, st: &mut LogsUi, id: &str) {
    let p = pal_ui(ui);
    if st.for_id != id {
        st.for_id = id.to_string();
        st.filter = LogFilter::default();
    }
    if !ctx.core.logs.contains_key(id) {
        ctx.core.start_logs(
            id,
            LogOptions {
                follow: true,
                timestamps: st.timestamps,
                tail: Some(ctx.settings.log_tail),
            },
            ctx.settings.log_max_lines,
        );
    }
    let Some(session) = ctx.core.logs.get(id) else {
        return;
    };
    let shared = session.shared.clone();

    let mut restart = false;
    let mut clear = false;
    let mut copy = false;
    ui.horizontal(|ui| {
        let sid = egui::Id::unique(SEARCH_ID);
        if ctx.focus_search {
            ui.memory_mut(|m| m.request_focus(sid));
        }
        search_box(ui, sid, &mut st.query, "Filter lines", 260.0);
        if chip(ui, "Timestamps", st.timestamps).clicked() {
            st.timestamps = !st.timestamps;
            restart = true;
        }
        if chip(ui, "Follow", st.follow).clicked() {
            st.follow = !st.follow;
        }
        if icons::button(ui, Icon::Copy, "Copy the visible lines", true).clicked() {
            copy = true;
        }
        if icons::button(
            ui,
            Icon::Trash,
            "Clear the view (the container keeps its logs)",
            true,
        )
        .clicked()
        {
            clear = true;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let g = shared.lock().unwrap_or_else(|e| e.into_inner());
            let (text, color) = match &g.status {
                LogStatus::Loading => ("Loading".to_string(), p.muted),
                LogStatus::Streaming => (format!("Live  {} lines", g.buf.len()), p.ok),
                LogStatus::Ended => (format!("Ended  {} lines", g.buf.len()), p.muted),
                LogStatus::Failed(_) => ("Stream failed".to_string(), p.err),
            };
            ui.label(RichText::new(text).color(color).small());
        });
    });
    ui.add_space(4.0);

    if restart {
        ctx.core.logs.remove(id);
        ctx.core.start_logs(
            id,
            LogOptions {
                follow: true,
                timestamps: st.timestamps,
                tail: Some(ctx.settings.log_tail),
            },
            ctx.settings.log_max_lines,
        );
        return;
    }

    let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
    if clear {
        g.buf.clear();
        st.filter = LogFilter::default();
    }
    st.filter.set(&st.query, false);
    let (buf, status) = (&g.buf, &g.status);
    st.filter.update(buf);
    let rows = st.filter.row_count(buf);

    if copy {
        let mut text = String::new();
        for r in 0..rows {
            if let Some(l) = st.filter.row_seq(buf, r).and_then(|s| buf.get_seq(s)) {
                if st.timestamps
                    && let Some(ts) = &l.ts
                {
                    text.push_str(ts);
                    text.push(' ');
                }
                text.push_str(&ansi::strip(&l.text));
                text.push('\n');
            }
        }
        ui.ctx().copy_text(text);
        ctx.core.toast(format!("Copied {rows} lines"), false);
    }

    // Terminal-like surface.
    let frame = egui::Frame::new()
        .fill(p.term_bg)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(8, 6));
    frame.show(ui, |ui| {
        ui.set_min_size(ui.available_size());
        if rows == 0 {
            let msg = match status {
                LogStatus::Failed(e) => e.clone(),
                LogStatus::Loading => "Waiting for the first lines".to_string(),
                _ if st.filter.is_active() => "No line matches the filter".to_string(),
                _ => "This container has not written anything yet".to_string(),
            };
            let col = if matches!(status, LogStatus::Failed(_)) {
                p.err
            } else {
                p.muted
            };
            ui.label(RichText::new(msg).color(col));
            return;
        }
        let font = FontId::monospace(12.5);
        let row_h = ui.fonts_mut(|f| f.row_height(&font)) + 1.0;
        let hovered = ui.rect_contains_pointer(ui.max_rect());
        if st.follow && hovered && ui.input(|i| i.smooth_scroll_delta.y > 0.0) {
            st.follow = false;
        }
        let needle = st.filter.query().to_lowercase();
        ScrollArea::both()
            .auto_shrink([false, false])
            .stick_to_bottom(st.follow)
            .show_rows(ui, row_h, rows, |ui, range| {
                ui.spacing_mut().item_spacing.y = 1.0;
                for r in range {
                    if let Some(line) = st.filter.row_seq(buf, r).and_then(|s| buf.get_seq(s)) {
                        let job = line_job(line, st.timestamps, &font, p, &needle);
                        ui.add(egui::Label::new(job).wrap_mode(egui::TextWrapMode::Extend));
                    }
                }
            });
    });
}

/// Styled text for one log line: optional time, then the ANSI-colored message.
pub fn line_job(
    line: &LogLine,
    timestamps: bool,
    font: &FontId,
    p: &Pal,
    needle: &str,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    if timestamps && let Some(ts) = &line.ts {
        job.append(
            &format!("{} ", short_time(ts)),
            0.0,
            TextFormat::simple(font.clone(), p.muted),
        );
    }
    for span in ansi::parse(&line.text) {
        let mut fg = span
            .style
            .fg
            .map(|c| ansi::to_color32(c, p.dark))
            .unwrap_or(p.term_fg);
        let mut bg = span.style.bg.map(|c| ansi::to_color32(c, p.dark));
        if span.style.reverse {
            let f = bg.take().unwrap_or(p.term_bg);
            bg = Some(fg);
            fg = f;
        }
        if span.style.dim {
            fg = fg.linear_multiply(0.65);
        }
        let mut fmt = TextFormat {
            font_id: font.clone(),
            color: fg,
            italics: span.style.italic,
            underline: if span.style.underline {
                Stroke::new(1.0, fg)
            } else {
                Stroke::NONE
            },
            ..Default::default()
        };
        if let Some(bg) = bg {
            fmt.background = bg;
        }
        push_highlighted(&mut job, &span.text, fmt, needle, p);
    }
    if job.text.is_empty() {
        job.append(" ", 0.0, TextFormat::simple(font.clone(), p.term_fg));
    }
    job
}

/// Appends `text`, painting case-insensitive matches of `needle` (already lowercase).
fn push_highlighted(job: &mut LayoutJob, text: &str, fmt: TextFormat, needle: &str, p: &Pal) {
    if needle.is_empty() {
        job.append(text, 0.0, fmt);
        return;
    }
    let lower = text.to_lowercase();
    // Lowercasing can change byte lengths for some scripts; then indices do not line up.
    if lower.len() != text.len() {
        job.append(text, 0.0, fmt);
        return;
    }
    let mut at = 0;
    while let Some(i) = lower[at..].find(needle) {
        let (s, e) = (at + i, at + i + needle.len());
        if !text.is_char_boundary(s) || !text.is_char_boundary(e) {
            break;
        }
        if s > at {
            job.append(&text[at..s], 0.0, fmt.clone());
        }
        let mut hit = fmt.clone();
        hit.background = p.warn.linear_multiply(0.35);
        job.append(&text[s..e], 0.0, hit);
        at = e;
    }
    if at < text.len() {
        job.append(&text[at..], 0.0, fmt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::pal;
    use egui::Color32;

    #[test]
    fn highlights_matches_case_insensitively() {
        let p = pal(true);
        let mut job = LayoutJob::default();
        let fmt = TextFormat::simple(FontId::monospace(12.0), Color32::WHITE);
        push_highlighted(&mut job, "GET /Health ok /health", fmt, "/health", p);
        assert_eq!(job.text, "GET /Health ok /health");
        // plain, hit, plain, hit
        assert_eq!(job.sections.len(), 4);
        assert_ne!(job.sections[1].format.background, Color32::TRANSPARENT);
        assert_eq!(job.sections[0].format.background, Color32::TRANSPARENT);
    }

    #[test]
    fn line_without_text_still_has_height() {
        let p = pal(true);
        let line = LogLine {
            text: String::new(),
            stderr: false,
            ts: None,
        };
        let job = line_job(&line, false, &FontId::monospace(12.0), p, "");
        assert_eq!(job.text, " ");
    }

    #[test]
    fn ansi_colors_become_sections() {
        let p = pal(true);
        let line = LogLine {
            text: "\x1b[31merror\x1b[0m: boom".into(),
            stderr: true,
            ts: Some("2025-01-02T03:04:05.123456789Z".into()),
        };
        let job = line_job(&line, true, &FontId::monospace(12.0), p, "");
        assert!(job.text.starts_with("03:04:05"));
        assert!(job.text.ends_with("error: boom"));
        assert!(job.sections.len() >= 3);
    }
}
