//! A small SGR (colors and text attributes) parser for container logs, plus the 256-color palette
//! shared with the terminal view. Everything that is not a color change (cursor movement, erase,
//! title changes, ...) is dropped: logs are lines, not a screen.

use egui::Color32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnsiColor {
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Style {
    pub fg: Option<AnsiColor>,
    pub bg: Option<AnsiColor>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub reverse: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: Style,
}

/// Splits `input` into runs of equally styled text.
pub fn parse(input: &str) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    let mut style = Style::default();
    let mut cur = String::new();
    let mut chars = input.chars().peekable();

    let flush = |cur: &mut String, style: Style, spans: &mut Vec<Span>| {
        if !cur.is_empty() {
            spans.push(Span {
                text: std::mem::take(cur),
                style,
            });
        }
    };

    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            // Other control characters would render as boxes.
            if c == '\t' {
                cur.push_str("    ");
            } else if c == '\r' || (c.is_control() && c != '\n') {
                // dropped
            } else {
                cur.push(c);
            }
            continue;
        }
        match chars.peek().copied() {
            Some('[') => {
                chars.next();
                let mut params = String::new();
                let mut final_byte = None;
                for n in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&n) {
                        final_byte = Some(n);
                        break;
                    }
                    params.push(n);
                }
                if final_byte == Some('m') {
                    flush(&mut cur, style, &mut spans);
                    apply_sgr(&mut style, &params);
                }
            }
            Some(']') => {
                // OSC: up to BEL or ESC \
                chars.next();
                while let Some(n) = chars.next() {
                    if n == '\u{7}' {
                        break;
                    }
                    if n == '\u{1b}' {
                        chars.next();
                        break;
                    }
                }
            }
            Some(c) if ('\u{20}'..='\u{2f}').contains(&c) => {
                // Charset designation and similar (ESC ( B): intermediates, then one final byte.
                while chars
                    .next_if(|n| ('\u{20}'..='\u{2f}').contains(n))
                    .is_some()
                {}
                chars.next();
            }
            Some(_) => {
                // Two-character escape (ESC c, ESC =, ...).
                chars.next();
            }
            None => {}
        }
    }
    flush(&mut cur, style, &mut spans);
    spans
}

fn apply_sgr(style: &mut Style, params: &str) {
    let nums: Vec<u32> = if params.is_empty() {
        vec![0]
    } else {
        params
            .split([';', ':'])
            .map(|p| p.parse::<u32>().unwrap_or(0))
            .collect()
    };
    let mut i = 0;
    while i < nums.len() {
        match nums[i] {
            0 => *style = Style::default(),
            1 => style.bold = true,
            2 => style.dim = true,
            3 => style.italic = true,
            4 => style.underline = true,
            7 => style.reverse = true,
            22 => {
                style.bold = false;
                style.dim = false;
            }
            23 => style.italic = false,
            24 => style.underline = false,
            27 => style.reverse = false,
            n @ 30..=37 => style.fg = Some(AnsiColor::Indexed((n - 30) as u8)),
            38 | 48 => {
                let is_fg = nums[i] == 38;
                let color = match nums.get(i + 1) {
                    Some(5) => nums.get(i + 2).map(|&n| {
                        i += 2;
                        AnsiColor::Indexed(n.min(255) as u8)
                    }),
                    Some(2) if nums.len() >= i + 5 => {
                        let c = AnsiColor::Rgb(
                            nums[i + 2].min(255) as u8,
                            nums[i + 3].min(255) as u8,
                            nums[i + 4].min(255) as u8,
                        );
                        i += 4;
                        Some(c)
                    }
                    _ => None,
                };
                if is_fg {
                    style.fg = color;
                } else {
                    style.bg = color;
                }
            }
            39 => style.fg = None,
            n @ 40..=47 => style.bg = Some(AnsiColor::Indexed((n - 40) as u8)),
            49 => style.bg = None,
            n @ 90..=97 => style.fg = Some(AnsiColor::Indexed((n - 90 + 8) as u8)),
            n @ 100..=107 => style.bg = Some(AnsiColor::Indexed((n - 100 + 8) as u8)),
            _ => {}
        }
        i += 1;
    }
}

/// The text without any escape sequences (what search and copy operate on).
pub fn strip(input: &str) -> String {
    parse(input).into_iter().map(|s| s.text).collect()
}

const DARK_16: [[u8; 3]; 16] = [
    [0, 0, 0],
    [205, 49, 49],
    [13, 188, 121],
    [229, 229, 16],
    [36, 114, 200],
    [188, 63, 188],
    [17, 168, 205],
    [204, 204, 204],
    [102, 102, 102],
    [241, 76, 76],
    [35, 209, 139],
    [245, 245, 67],
    [59, 142, 234],
    [214, 112, 214],
    [41, 184, 219],
    [242, 242, 242],
];

const LIGHT_16: [[u8; 3]; 16] = [
    [0, 0, 0],
    [194, 54, 33],
    [37, 140, 60],
    [150, 120, 0],
    [36, 84, 190],
    [160, 50, 160],
    [14, 130, 160],
    [100, 100, 100],
    [85, 85, 85],
    [205, 49, 49],
    [20, 150, 90],
    [130, 110, 0],
    [30, 100, 210],
    [180, 70, 180],
    [20, 140, 170],
    [30, 30, 30],
];

/// xterm 256-color palette; the first 16 depend on the theme so "white" stays readable.
pub fn indexed_rgb(n: u8, dark: bool) -> [u8; 3] {
    match n {
        0..=15 => {
            if dark {
                DARK_16[n as usize]
            } else {
                LIGHT_16[n as usize]
            }
        }
        16..=231 => {
            let n = n - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            [level(n / 36), level(n / 6 % 6), level(n % 6)]
        }
        232..=255 => {
            let v = 8 + (n - 232) * 10;
            [v, v, v]
        }
    }
}

pub fn to_color32(c: AnsiColor, dark: bool) -> Color32 {
    let [r, g, b] = match c {
        AnsiColor::Indexed(n) => indexed_rgb(n, dark),
        AnsiColor::Rgb(r, g, b) => [r, g, b],
    };
    Color32::from_rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_one_span() {
        let s = parse("hello world");
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].text, "hello world");
        assert_eq!(s[0].style, Style::default());
    }

    #[test]
    fn colors_and_reset() {
        let s = parse("\x1b[31mERROR\x1b[0m done");
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].text, "ERROR");
        assert_eq!(s[0].style.fg, Some(AnsiColor::Indexed(1)));
        assert_eq!(s[1].text, " done");
        assert_eq!(s[1].style, Style::default());
    }

    #[test]
    fn bold_bright_and_background() {
        let s = parse("\x1b[1;92;44mok\x1b[22;49m x");
        assert_eq!(s[0].style.fg, Some(AnsiColor::Indexed(10)));
        assert_eq!(s[0].style.bg, Some(AnsiColor::Indexed(4)));
        assert!(s[0].style.bold);
        assert!(!s[1].style.bold);
        assert_eq!(s[1].style.bg, None);
        assert_eq!(s[1].style.fg, Some(AnsiColor::Indexed(10)));
    }

    #[test]
    fn extended_colors() {
        let s = parse("\x1b[38;5;208mA\x1b[38;2;1;2;3mB\x1b[48;5;17mC");
        assert_eq!(s[0].style.fg, Some(AnsiColor::Indexed(208)));
        assert_eq!(s[1].style.fg, Some(AnsiColor::Rgb(1, 2, 3)));
        assert_eq!(s[2].style.bg, Some(AnsiColor::Indexed(17)));
    }

    #[test]
    fn non_color_sequences_are_dropped() {
        assert_eq!(
            strip("a\x1b[2Kb\x1b[1;1Hc\x1b]0;title\x07d\x1b(Be"),
            "abcde"
        );
        assert_eq!(strip("tab\there\r"), "tab    here");
    }

    #[test]
    fn truncated_escape_does_not_panic() {
        assert_eq!(strip("abc\x1b"), "abc");
        assert_eq!(strip("abc\x1b[31"), "abc");
        assert_eq!(strip("\x1b["), "");
    }

    #[test]
    fn palette_ranges() {
        assert_eq!(indexed_rgb(16, true), [0, 0, 0]);
        assert_eq!(indexed_rgb(231, true), [255, 255, 255]);
        assert_eq!(indexed_rgb(232, true), [8, 8, 8]);
        assert_eq!(indexed_rgb(255, true), [238, 238, 238]);
        // Theme-dependent base colors.
        assert_ne!(indexed_rgb(7, true), indexed_rgb(7, false));
    }
}
