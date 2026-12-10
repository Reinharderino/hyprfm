//! Minimal ANSI/SGR renderer: turns console output (bat, eza, chafa, …)
//! into egui `LayoutJob`s, one per line, carrying style across lines.

use eframe::egui::{text::LayoutJob, Color32, FontId, Stroke, TextFormat};

#[derive(Clone)]
pub struct Palette {
    pub colors: [Color32; 16],
    pub fg: Color32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Col {
    Default,
    Idx(u8),
    Rgb(Color32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct St {
    fg: Col,
    bg: Col,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
    reverse: bool,
}

impl Default for St {
    fn default() -> Self {
        St { fg: Col::Default, bg: Col::Default, bold: false, dim: false, italic: false, underline: false, reverse: false }
    }
}

fn idx256(n: u8, pal: &Palette) -> Color32 {
    match n {
        0..=15 => pal.colors[n as usize],
        16..=231 => {
            let n = n - 16;
            let c = |v: u8| if v == 0 { 0 } else { 55 + 40 * v };
            Color32::from_rgb(c(n / 36), c((n / 6) % 6), c(n % 6))
        }
        _ => {
            let g = 8 + 10 * (n - 232);
            Color32::from_rgb(g, g, g)
        }
    }
}

fn apply_sgr(st: &mut St, params: &str) {
    let nums: Vec<u16> = if params.is_empty() {
        vec![0]
    } else {
        params.split([';', ':']).map(|p| p.parse().unwrap_or(0)).collect()
    };
    let mut i = 0;
    while i < nums.len() {
        match nums[i] {
            0 => *st = St::default(),
            1 => st.bold = true,
            2 => st.dim = true,
            3 => st.italic = true,
            4 => st.underline = true,
            7 => st.reverse = true,
            22 => {
                st.bold = false;
                st.dim = false
            }
            23 => st.italic = false,
            24 => st.underline = false,
            27 => st.reverse = false,
            n @ 30..=37 => st.fg = Col::Idx((n - 30) as u8),
            39 => st.fg = Col::Default,
            n @ 40..=47 => st.bg = Col::Idx((n - 40) as u8),
            49 => st.bg = Col::Default,
            n @ 90..=97 => st.fg = Col::Idx((n - 90 + 8) as u8),
            n @ 100..=107 => st.bg = Col::Idx((n - 100 + 8) as u8),
            n @ (38 | 48) => {
                let target = if n == 38 { &mut st.fg } else { &mut st.bg };
                match nums.get(i + 1) {
                    Some(5) => {
                        if let Some(&c) = nums.get(i + 2) {
                            *target = Col::Idx(c.min(255) as u8);
                        }
                        i += 2;
                    }
                    Some(2) => {
                        if i + 4 < nums.len() {
                            let c = |k: usize| nums[i + k].min(255) as u8;
                            *target = Col::Rgb(Color32::from_rgb(c(2), c(3), c(4)));
                        }
                        i += 4;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        i += 1;
    }
}

fn resolve(c: Col, bold: bool, pal: &Palette) -> Option<Color32> {
    match c {
        Col::Default => None,
        Col::Idx(i) if bold && i < 8 => Some(pal.colors[i as usize + 8]),
        Col::Idx(i) => Some(idx256(i, pal)),
        Col::Rgb(c) => Some(c),
    }
}

fn flush(job: &mut LayoutJob, buf: &mut String, st: St, font: &FontId, pal: &Palette) {
    if buf.is_empty() {
        return;
    }
    let mut fg = resolve(st.fg, st.bold, pal).unwrap_or(pal.fg);
    let mut bg = resolve(st.bg, false, pal);
    if st.reverse {
        let old = fg;
        fg = bg.unwrap_or(Color32::BLACK);
        bg = Some(old);
    }
    if st.dim {
        fg = fg.gamma_multiply(0.6);
    }
    job.append(
        buf,
        0.0,
        TextFormat {
            font_id: font.clone(),
            color: fg,
            background: bg.unwrap_or(Color32::TRANSPARENT),
            italics: st.italic,
            underline: if st.underline { Stroke::new(1.0_f32, fg) } else { Stroke::NONE },
            ..Default::default()
        },
    );
    buf.clear();
}

const MAX_LINE_CHARS: usize = 4000;

/// Parse ANSI text into at most `max_lines` layout jobs (one per line).
pub fn parse_lines(input: &str, font: &FontId, pal: &Palette, max_lines: usize) -> Vec<LayoutJob> {
    let mut lines = Vec::new();
    let mut job = LayoutJob::default();
    let mut st = St::default();
    let mut buf = String::new();
    let mut line_len = 0usize;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.peek() {
                Some('[') => {
                    chars.next();
                    let mut params = String::new();
                    let mut fin = None;
                    while let Some(&n) = chars.peek() {
                        chars.next();
                        if ('\x40'..='\x7e').contains(&n) {
                            fin = Some(n);
                            break;
                        }
                        params.push(n);
                    }
                    if fin == Some('m') {
                        flush(&mut job, &mut buf, st, font, pal);
                        apply_sgr(&mut st, &params);
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(n) = chars.next() {
                        if n == '\x07' {
                            break;
                        }
                        if n == '\x1b' {
                            if chars.peek() == Some(&'\\') {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            },
            '\n' => {
                flush(&mut job, &mut buf, st, font, pal);
                lines.push(std::mem::take(&mut job));
                line_len = 0;
                if lines.len() >= max_lines {
                    return lines;
                }
            }
            '\r' => {
                if chars.peek() != Some(&'\n') {
                    // carriage return: the line is being redrawn (progress bars)
                    job = LayoutJob::default();
                    buf.clear();
                    line_len = 0;
                }
            }
            '\t' => {
                let n = 4 - (line_len % 4);
                buf.extend(std::iter::repeat(' ').take(n));
                line_len += n;
            }
            c if c.is_control() => {}
            c => {
                if line_len < MAX_LINE_CHARS {
                    buf.push(c);
                } else if line_len == MAX_LINE_CHARS {
                    buf.push('…');
                }
                line_len += 1;
            }
        }
    }
    flush(&mut job, &mut buf, st, font, pal);
    if !job.text.is_empty() || lines.is_empty() {
        lines.push(job);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pal() -> Palette {
        let mut colors = [Color32::WHITE; 16];
        colors[1] = Color32::RED;
        colors[9] = Color32::LIGHT_RED;
        Palette { colors, fg: Color32::GRAY }
    }

    #[test]
    fn plain_text_lines() {
        let l = parse_lines("a\nb\n", &FontId::monospace(12.0), &pal(), 100);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].text, "a");
        assert_eq!(l[1].text, "b");
    }

    #[test]
    fn colors_and_strip() {
        let l = parse_lines("\x1b[31mred\x1b[0m ok \x1b[1;31mB\x1b[0m", &FontId::monospace(12.0), &pal(), 100);
        assert_eq!(l[0].text, "red ok B");
        assert_eq!(l[0].sections[0].format.color, Color32::RED);
        assert_eq!(l[0].sections[1].format.color, Color32::GRAY);
        assert_eq!(l[0].sections[2].format.color, Color32::LIGHT_RED);
    }

    #[test]
    fn truecolor_bg_and_osc() {
        let l = parse_lines("\x1b]8;;http://x\x07\x1b[48;2;1;2;3m▀\x1b[0m\x1b[?25l", &FontId::monospace(12.0), &pal(), 100);
        assert_eq!(l[0].text, "▀");
        assert_eq!(l[0].sections[0].format.background, Color32::from_rgb(1, 2, 3));
    }

    #[test]
    fn carriage_return_redraw_and_limit() {
        let l = parse_lines("10%\r50%\r100%\nx\ny\nz", &FontId::monospace(12.0), &pal(), 2);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].text, "100%");
    }
}
