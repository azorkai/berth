//! The terminal tab: a vt100 screen drawn in egui, keyboard in, resize out.

use egui::text::{LayoutJob, TextFormat};
use egui::{
    Color32, CornerRadius, Event, EventFilter, FontId, Key, Modifiers, Pos2, Rect, RichText, Sense,
    Stroke, Ui, pos2, vec2,
};

use super::Ctx;
use super::icons::{self, Icon};
use super::theme::{Pal, pal_ui};
use crate::ansi;
use crate::term::TermStatus;

#[derive(Default)]
pub struct TermUi {
    /// (row, col) anchor and head of the mouse selection, in screen cells.
    selection: Option<((u16, u16), (u16, u16))>,
    focused_once: bool,
    pub focused: bool,
    for_id: String,
}

/// Bytes a terminal expects for a key press, or `None` when the key is not a terminal key.
pub fn key_bytes(key: Key, m: Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    use Key::*;
    let csi = |c: char| -> Vec<u8> {
        if m.shift || m.ctrl || m.alt {
            let n = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.ctrl);
            format!("\x1b[1;{n}{c}").into_bytes()
        } else if app_cursor {
            format!("\x1bO{c}").into_bytes()
        } else {
            format!("\x1b[{c}").into_bytes()
        }
    };
    let tilde = |n: u8| format!("\x1b[{n}~").into_bytes();
    let bytes = match key {
        Enter => b"\r".to_vec(),
        Backspace => {
            if m.ctrl {
                vec![0x08]
            } else {
                vec![0x7f]
            }
        }
        Tab => {
            if m.shift {
                b"\x1b[Z".to_vec()
            } else {
                b"\t".to_vec()
            }
        }
        Escape => vec![0x1b],
        ArrowUp => csi('A'),
        ArrowDown => csi('B'),
        ArrowRight => csi('C'),
        ArrowLeft => csi('D'),
        Home => csi('H'),
        End => csi('F'),
        PageUp => tilde(5),
        PageDown => tilde(6),
        Insert => tilde(2),
        Delete => tilde(3),
        F1 => b"\x1bOP".to_vec(),
        F2 => b"\x1bOQ".to_vec(),
        F3 => b"\x1bOR".to_vec(),
        F4 => b"\x1bOS".to_vec(),
        F5 => tilde(15),
        F6 => tilde(17),
        F7 => tilde(18),
        F8 => tilde(19),
        F9 => tilde(20),
        F10 => tilde(21),
        F11 => tilde(23),
        F12 => tilde(24),
        other => {
            // Ctrl+letter -> control code (Ctrl+C = 0x03, Ctrl+D = 0x04, ...).
            if m.ctrl && !m.alt && !m.command {
                let name = other.name();
                let c = name.chars().next().filter(|_| name.len() == 1)?;
                if c.is_ascii_alphabetic() {
                    return Some(vec![c.to_ascii_uppercase() as u8 - b'A' + 1]);
                }
                return match c {
                    '[' => Some(vec![0x1b]),
                    '\\' => Some(vec![0x1c]),
                    ']' => Some(vec![0x1d]),
                    _ => None,
                };
            }
            return None;
        }
    };
    Some(bytes)
}

/// Orders a selection so that `.0` is not after `.1` (row-major).
pub fn normalize(sel: ((u16, u16), (u16, u16))) -> ((u16, u16), (u16, u16)) {
    if sel.0 <= sel.1 { sel } else { (sel.1, sel.0) }
}

fn color(c: vt100::Color, default: Color32, dark: bool) -> Color32 {
    match c {
        vt100::Color::Default => default,
        vt100::Color::Idx(i) => {
            let [r, g, b] = ansi::indexed_rgb(i, dark);
            Color32::from_rgb(r, g, b)
        }
        vt100::Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
    }
}

pub fn show(ui: &mut Ui, ctx: &mut Ctx, st: &mut TermUi, id: &str) {
    let p = pal_ui(ui);
    if st.for_id != id {
        st.for_id = id.to_string();
        st.selection = None;
        st.focused_once = false;
    }
    let font = FontId::monospace(ctx.settings.terminal_font_size);
    let (cell_w, cell_h) = ui.fonts_mut(|f| (f.glyph_width(&font, 'M'), f.row_height(&font)));

    // Toolbar.
    let mut restart = false;
    ui.horizontal(|ui| {
        if icons::labeled(ui, Icon::Restart, "New shell", true).clicked() {
            restart = true;
        }
        ui.add_space(6.0);
        ui.label(
            RichText::new("Click the terminal to type. Ctrl+Shift+C copies a selection, Ctrl+Shift+V pastes. Scroll for history.")
                .color(p.muted)
                .small(),
        );
    });
    ui.add_space(4.0);

    let avail = ui.available_rect_before_wrap();
    let pad = 8.0;
    let cols = (((avail.width() - 2.0 * pad) / cell_w).floor() as i32).clamp(20, 400) as u16;
    let rows = (((avail.height() - 2.0 * pad) / cell_h).floor() as i32).clamp(4, 200) as u16;

    if restart {
        ctx.core.terms.remove(id);
    }
    if !ctx.core.terms.contains_key(id) {
        ctx.core.start_terminal(id, cols, rows);
    }
    let Some(session) = ctx.core.terms.get_mut(id) else {
        return;
    };
    session.resize(cols, rows);

    let (rect, resp) = ui.allocate_exact_size(avail.size(), Sense::click_and_drag());
    let wid = resp.id;
    if !st.focused_once {
        ui.memory_mut(|m| m.request_focus(wid));
        st.focused_once = true;
    }
    if resp.clicked() || resp.drag_started() {
        ui.memory_mut(|m| m.request_focus(wid));
    }
    let has_focus = ui.memory(|m| m.has_focus(wid));
    st.focused = has_focus;
    if has_focus {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                wid,
                EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
        });
    }

    let origin = pos2(rect.left() + pad, rect.top() + pad);
    let cell_at = |pos: Pos2| -> (u16, u16) {
        let c = ((pos.x - origin.x) / cell_w)
            .floor()
            .clamp(0.0, cols as f32 - 1.0) as u16;
        let r = ((pos.y - origin.y) / cell_h)
            .floor()
            .clamp(0.0, rows as f32 - 1.0) as u16;
        (r, c)
    };
    if resp.drag_started() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let c = cell_at(pos);
            st.selection = Some((c, c));
        }
    } else if resp.dragged() {
        if let (Some(pos), Some(sel)) = (resp.interact_pointer_pos(), st.selection.as_mut()) {
            sel.1 = cell_at(pos);
        }
    } else if resp.clicked() {
        st.selection = None;
    }

    // Scrollback with the wheel.
    let shared = session.shared.clone();
    if resp.hovered() {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        if dy.abs() > 0.5
            && let Ok(mut s) = shared.lock()
        {
            let cur = s.parser.screen().scrollback() as f32;
            let next = (cur + dy / cell_h).max(0.0) as usize;
            s.parser.screen_mut().set_scrollback(next);
        }
    }

    // Keyboard.
    let mut to_send: Vec<u8> = Vec::new();
    let mut copy_selection = false;
    if has_focus {
        let (app_cursor, bracketed) = shared
            .lock()
            .map(|s| {
                (
                    s.parser.screen().application_cursor(),
                    s.parser.screen().bracketed_paste(),
                )
            })
            .unwrap_or((false, false));
        let events = ui.input(|i| i.events.clone());
        for ev in events {
            match ev {
                Event::Text(t) => to_send.extend_from_slice(t.as_bytes()),
                Event::Paste(t) => {
                    if bracketed {
                        to_send.extend_from_slice(b"\x1b[200~");
                        to_send.extend_from_slice(t.replace("\r\n", "\n").as_bytes());
                        to_send.extend_from_slice(b"\x1b[201~");
                    } else {
                        to_send.extend_from_slice(
                            t.replace("\r\n", "\r").replace('\n', "\r").as_bytes(),
                        );
                    }
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    if modifiers.ctrl && key == Key::V {
                        // egui follows with an Event::Paste carrying the clipboard.
                        continue;
                    }
                    if modifiers.ctrl
                        && key == Key::C
                        && (modifiers.shift || st.selection.is_some())
                    {
                        copy_selection = true;
                        continue;
                    }
                    if let Some(b) = key_bytes(key, modifiers, app_cursor) {
                        to_send.extend_from_slice(&b);
                    }
                }
                _ => {}
            }
        }
    }
    if !to_send.is_empty() {
        if let Ok(mut s) = shared.lock() {
            s.parser.screen_mut().set_scrollback(0);
        }
        if let Some(session) = ctx.core.terms.get(id) {
            session.send(to_send);
        }
    }

    // Paint.
    let g = shared.lock().unwrap_or_else(|e| e.into_inner());
    let screen = g.parser.screen();
    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        CornerRadius::same(8),
        p.term_bg,
        Stroke::new(
            1.0,
            if has_focus {
                p.accent.linear_multiply(0.8)
            } else {
                p.border
            },
        ),
        egui::StrokeKind::Inside,
    );
    let (srows, scols) = screen.size();
    for r in 0..srows.get().min(rows) {
        let job = row_job(screen, r, scols.get().min(cols), &font, p);
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        painter.galley(
            pos2(origin.x, origin.y + r as f32 * cell_h),
            galley,
            p.term_fg,
        );
    }
    if let Some(sel) = st.selection {
        let (a, b) = normalize(sel);
        for r in a.0..=b.0.min(rows - 1) {
            let c0 = if r == a.0 { a.1 } else { 0 };
            let c1 = if r == b.0 { b.1 } else { cols - 1 };
            let x0 = origin.x + c0 as f32 * cell_w;
            let x1 = origin.x + (c1 + 1) as f32 * cell_w;
            painter.rect_filled(
                Rect::from_min_max(
                    pos2(x0, origin.y + r as f32 * cell_h),
                    pos2(x1, origin.y + (r + 1) as f32 * cell_h),
                ),
                CornerRadius::ZERO,
                p.accent.linear_multiply(0.35),
            );
        }
    }
    if !screen.hide_cursor() && screen.scrollback() == 0 {
        let (cr, cc) = screen.cursor_position();
        let r = Rect::from_min_size(
            pos2(origin.x + cc as f32 * cell_w, origin.y + cr as f32 * cell_h),
            vec2(cell_w, cell_h),
        );
        if has_focus {
            painter.rect_filled(r, CornerRadius::ZERO, p.accent.linear_multiply(0.75));
        } else {
            painter.rect_stroke(
                r,
                CornerRadius::ZERO,
                Stroke::new(1.0, p.accent),
                egui::StrokeKind::Inside,
            );
        }
    }
    if copy_selection && let Some(sel) = st.selection {
        let (a, b) = normalize(sel);
        let text = screen.contents_between(a.0, a.1, b.0, b.1 + 1);
        ui.ctx().copy_text(text.trim_end().to_string());
        st.selection = None;
    }
    let status = g.status.clone();
    drop(g);

    match status {
        TermStatus::Starting => overlay(ui, rect, p, "Opening a shell", None),
        TermStatus::Ended(why) => {
            let msg = why.unwrap_or_else(|| "The shell exited".to_string());
            overlay(
                ui,
                rect,
                p,
                &msg,
                Some("Press \"New shell\" to start another."),
            );
        }
        TermStatus::Running => {}
    }
}

fn overlay(ui: &Ui, rect: Rect, p: &Pal, title: &str, sub: Option<&str>) {
    let painter = ui.painter_at(rect);
    let bar = Rect::from_min_size(
        pos2(rect.left() + 12.0, rect.bottom() - 46.0),
        vec2(rect.width() - 24.0, 34.0),
    );
    painter.rect_filled(bar, CornerRadius::same(6), p.card);
    painter.rect_stroke(
        bar,
        CornerRadius::same(6),
        Stroke::new(1.0, p.border),
        egui::StrokeKind::Inside,
    );
    let text = match sub {
        Some(s) => format!("{title}. {s}"),
        None => title.to_string(),
    };
    painter.text(
        pos2(bar.left() + 12.0, bar.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        FontId::proportional(13.0),
        p.text,
    );
}

/// One screen row as styled text. Cells with equal attributes are merged into one section.
fn row_job(screen: &vt100::Screen, row: u16, cols: u16, font: &FontId, p: &Pal) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let mut run = String::new();
    let mut cur: Option<TextFormat> = None;
    let flush = |job: &mut LayoutJob, run: &mut String, fmt: &Option<TextFormat>| {
        if let (false, Some(f)) = (run.is_empty(), fmt) {
            job.append(run, 0.0, f.clone());
            run.clear();
        }
    };
    let mut col = 0;
    while col < cols {
        let Some(cell) = screen.cell(row, col) else {
            break;
        };
        if cell.is_wide_continuation() {
            col += 1;
            continue;
        }
        let mut fg = color(cell.fgcolor(), p.term_fg, p.dark);
        let mut bg = match cell.bgcolor() {
            vt100::Color::Default => None,
            c => Some(color(c, p.term_bg, p.dark)),
        };
        if cell.inverse() {
            let f = bg.take().unwrap_or(p.term_bg);
            bg = Some(fg);
            fg = f;
        }
        if cell.dim() {
            fg = fg.linear_multiply(0.65);
        }
        if cell.bold() && cell.fgcolor() == vt100::Color::Default {
            fg = if p.dark {
                Color32::WHITE
            } else {
                Color32::BLACK
            };
        }
        let fmt = TextFormat {
            font_id: font.clone(),
            color: fg,
            background: bg.unwrap_or(Color32::TRANSPARENT),
            italics: cell.italic(),
            underline: if cell.underline() {
                Stroke::new(1.0, fg)
            } else {
                Stroke::NONE
            },
            ..Default::default()
        };
        if cur.as_ref() != Some(&fmt) {
            flush(&mut job, &mut run, &cur);
            cur = Some(fmt);
        }
        let ch = cell.contents();
        if ch.is_empty() {
            run.push(' ');
        } else {
            run.push_str(ch);
        }
        col += if cell.is_wide() { 2 } else { 1 };
    }
    flush(&mut job, &mut run, &cur);
    if job.text.is_empty() {
        job.append(" ", 0.0, TextFormat::simple(font.clone(), p.term_fg));
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_and_navigation_keys() {
        let none = Modifiers::NONE;
        assert_eq!(key_bytes(Key::Enter, none, false), Some(b"\r".to_vec()));
        assert_eq!(key_bytes(Key::Backspace, none, false), Some(vec![0x7f]));
        assert_eq!(
            key_bytes(Key::ArrowUp, none, false),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            key_bytes(Key::ArrowUp, none, true),
            Some(b"\x1bOA".to_vec())
        );
        assert_eq!(
            key_bytes(Key::ArrowRight, Modifiers::CTRL, false),
            Some(b"\x1b[1;5C".to_vec())
        );
        assert_eq!(
            key_bytes(Key::Delete, none, false),
            Some(b"\x1b[3~".to_vec())
        );
        assert_eq!(
            key_bytes(Key::Tab, Modifiers::SHIFT, false),
            Some(b"\x1b[Z".to_vec())
        );
        assert_eq!(key_bytes(Key::F5, none, false), Some(b"\x1b[15~".to_vec()));
        assert_eq!(key_bytes(Key::Escape, none, false), Some(vec![0x1b]));
    }

    #[test]
    fn ctrl_letters_become_control_codes() {
        assert_eq!(key_bytes(Key::C, Modifiers::CTRL, false), Some(vec![3]));
        assert_eq!(key_bytes(Key::D, Modifiers::CTRL, false), Some(vec![4]));
        assert_eq!(key_bytes(Key::L, Modifiers::CTRL, false), Some(vec![12]));
        // Plain letters arrive as text events, not through this path.
        assert_eq!(key_bytes(Key::A, Modifiers::NONE, false), None);
        assert_eq!(key_bytes(Key::A, Modifiers::ALT, false), None);
    }

    #[test]
    fn selection_is_ordered() {
        assert_eq!(normalize(((3, 5), (1, 2))), ((1, 2), (3, 5)));
        assert_eq!(normalize(((1, 2), (1, 9))), ((1, 2), (1, 9)));
    }

    #[test]
    fn rows_merge_equal_attributes() {
        let mut parser = vt100::Parser::new(crate::term::nz(5), crate::term::nz(20), 0);
        parser.process(b"plain \x1b[31mred\x1b[0m end");
        let p = crate::ui::theme::pal(true);
        let job = row_job(parser.screen(), 0, 20, &FontId::monospace(12.0), p);
        assert!(job.text.starts_with("plain red end"));
        // plain + red + plain (+ trailing blanks merged into the last run)
        assert_eq!(job.sections.len(), 3);
    }
}
