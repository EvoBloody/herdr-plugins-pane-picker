use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use unicode_width::UnicodeWidthChar;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PreviewMode {
    Wrap,
    #[default]
    Scroll,
}

pub fn classify_mode(processes: &[String], lines: &[Line<'_>]) -> PreviewMode {
    let names = processes
        .iter()
        .map(|name| {
            std::path::Path::new(name)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .trim_start_matches('-')
                .to_ascii_lowercase()
        })
        .collect::<Vec<_>>();
    let tui = |name: &str| {
        matches!(
            name,
            "claude"
                | "codex"
                | "aider"
                | "amp"
                | "opencode"
                | "gemini"
                | "copilot"
                | "vim"
                | "nvim"
                | "emacs"
                | "nano"
                | "micro"
                | "hx"
                | "helix"
                | "less"
                | "more"
                | "most"
                | "top"
                | "htop"
                | "btop"
                | "btm"
                | "nvtop"
                | "watch"
                | "tmux"
                | "herdr"
                | "fzf"
                | "lazygit"
                | "tig"
                | "k9s"
                | "ranger"
                | "yazi"
                | "nnn"
                | "mc"
        )
    };
    if names.iter().any(|name| tui(name)) {
        return PreviewMode::Scroll;
    }
    let text = lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>();
    // Borders, block graphics and aligned terminal frames are layout-sensitive,
    // even if a stream command (e.g. cat) happens to be displaying them.
    if text.iter().any(|line| {
        line.chars()
            .any(|c| matches!(c, '\u{2500}'..='\u{259f}' | '\u{2800}'..='\u{28ff}'))
            || (line.trim().starts_with('+')
                && line.trim().ends_with('+')
                && line.matches('-').count() >= 3)
    }) {
        return PreviewMode::Scroll;
    }
    let stream = |name: &str| {
        matches!(
            name,
            "sh" | "bash"
                | "zsh"
                | "fish"
                | "dash"
                | "ksh"
                | "nu"
                | "pwsh"
                | "cat"
                | "tail"
                | "head"
                | "grep"
                | "rg"
                | "ag"
                | "sed"
                | "awk"
                | "gawk"
                | "mawk"
                | "cut"
                | "sort"
                | "uniq"
                | "wc"
                | "tee"
                | "echo"
                | "printf"
                | "pwd"
                | "ls"
                | "find"
                | "fd"
                | "du"
                | "df"
                | "stat"
                | "file"
                | "curl"
                | "wget"
                | "ping"
                | "traceroute"
                | "dig"
                | "nslookup"
                | "cargo"
                | "rustc"
                | "mvn"
                | "gradle"
                | "javac"
                | "make"
                | "cmake"
                | "pytest"
        )
    };
    if !names.is_empty() && names.iter().all(|name| stream(name)) {
        return PreviewMode::Wrap;
    }
    if text
        .iter()
        .filter(|line| looks_like_log(line))
        .take(2)
        .count()
        >= 2
    {
        return PreviewMode::Wrap;
    }
    PreviewMode::Scroll
}
fn looks_like_log(line: &str) -> bool {
    let line = line.trim_start();
    let levels = ["TRACE", "DEBUG", "INFO", "WARN", "ERROR", "FATAL"];
    if levels.iter().any(|level| {
        line.starts_with(&format!("[{level}]")) || line.starts_with(&format!("{level} "))
    }) {
        return true;
    }
    let bytes = line.as_bytes();
    if bytes.len() >= 19
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && matches!(bytes[10], b'T' | b' ')
        && bytes[13] == b':'
        && bytes[16] == b':'
    {
        return true;
    }
    serde_json::from_str::<serde_json::Value>(line).is_ok_and(|v| {
        v.get("level").is_some() && (v.get("message").is_some() || v.get("msg").is_some())
    })
}

#[derive(Default)]
pub struct PreviewView {
    pub pane_id: Option<String>,
    pub generation: u64,
    pub lines: Vec<Line<'static>>,
    pub error: Option<String>,
    pub mode: PreviewMode,
    pub horizontal: u16,
    pub from_bottom: u16,
    pub(crate) max_horizontal: u16,
    pub(crate) max_vertical: u16,
}
impl PreviewView {
    pub fn set_bounds(&mut self, max_horizontal: u16, max_vertical: u16) {
        self.max_horizontal = if self.mode == PreviewMode::Wrap {
            0
        } else {
            max_horizontal
        };
        self.max_vertical = max_vertical;
        self.horizontal = self.horizontal.min(self.max_horizontal);
        self.from_bottom = self.from_bottom.min(self.max_vertical);
    }
    pub fn scroll(&mut self, horizontal: i16, upward: i16) {
        self.horizontal = self
            .horizontal
            .saturating_add_signed(horizontal)
            .min(self.max_horizontal);
        self.from_bottom = self
            .from_bottom
            .saturating_add_signed(upward)
            .min(self.max_vertical);
    }
    pub fn handle_key(&mut self, key: crossterm::event::KeyEvent) -> bool {
        use crossterm::event::{KeyCode, KeyEventKind, KeyModifiers};
        if key.kind == KeyEventKind::Release || key.modifiers != KeyModifiers::SHIFT {
            return false;
        }
        match key.code {
            KeyCode::Left => self.scroll(-4, 0),
            KeyCode::Right => self.scroll(4, 0),
            KeyCode::Up => self.scroll(0, 3),
            KeyCode::Down => self.scroll(0, -3),
            _ => return false,
        }
        true
    }
    pub fn set_mode(&mut self, mode: PreviewMode) {
        if self.mode != mode {
            self.mode = mode;
            self.horizontal = 0;
            self.from_bottom = 0;
        }
    }
    pub fn select(&mut self, pane: Option<String>) -> bool {
        if self.pane_id == pane {
            return false;
        }
        self.pane_id = pane;
        self.generation += 1;
        self.lines.clear();
        self.error = None;
        self.mode = PreviewMode::Scroll;
        self.horizontal = 0;
        self.from_bottom = 0;
        self.max_horizontal = 0;
        self.max_vertical = 0;
        true
    }
    pub fn apply(
        &mut self,
        pane: &str,
        generation: u64,
        result: Result<Vec<Line<'static>>, String>,
    ) -> bool {
        if self.pane_id.as_deref() != Some(pane) || generation != self.generation {
            return false;
        }
        match result {
            Ok(lines) => {
                self.lines = lines;
                self.error = None;
            }
            Err(error) => {
                self.lines.clear();
                self.error = Some(error);
            }
        }
        true
    }
}

#[derive(Default)]
struct AnsiText {
    lines: Vec<Line<'static>>,
    spans: Vec<Span<'static>>,
    text: String,
    style: Style,
    column: usize,
}
impl AnsiText {
    fn flush(&mut self) {
        if !self.text.is_empty() {
            self.spans
                .push(Span::styled(std::mem::take(&mut self.text), self.style));
        }
    }
    fn newline(&mut self) {
        self.flush();
        self.lines.push(Line::from(std::mem::take(&mut self.spans)));
        self.column = 0;
    }
    fn set_color(&mut self, foreground: bool, color: Color) {
        self.style = if foreground {
            self.style.fg(color)
        } else {
            self.style.bg(color)
        };
    }
}
impl vte::Perform for AnsiText {
    fn print(&mut self, c: char) {
        if !c.is_control() {
            self.text.push(c);
            self.column += c.width().unwrap_or(0);
        }
    }
    fn execute(&mut self, byte: u8) {
        match byte {
            b'\n' => self.newline(),
            b'\t' => {
                let n = 8 - self.column % 8;
                self.text.extend(std::iter::repeat_n(' ', n));
                self.column += n;
            }
            _ => {}
        }
    }
    fn csi_dispatch(
        &mut self,
        params: &vte::Params,
        intermediates: &[u8],
        ignore: bool,
        action: char,
    ) {
        // Reconstruct styled text only. Controls, OSC and DCS never reach the host.
        if ignore || action != 'm' || !intermediates.is_empty() {
            return;
        }
        self.flush();
        let groups = params.iter().collect::<Vec<_>>();
        let mut i = 0;
        while i < groups.len() {
            let group = groups[i];
            let n = group.first().copied().unwrap_or(0);
            match n {
                0 => self.style = Style::default(),
                1 => self.style = self.style.add_modifier(Modifier::BOLD),
                2 => self.style = self.style.add_modifier(Modifier::DIM),
                3 => self.style = self.style.add_modifier(Modifier::ITALIC),
                4 => self.style = self.style.add_modifier(Modifier::UNDERLINED),
                7 => self.style = self.style.add_modifier(Modifier::REVERSED),
                9 => self.style = self.style.add_modifier(Modifier::CROSSED_OUT),
                22 => self.style = self.style.remove_modifier(Modifier::BOLD | Modifier::DIM),
                23 => self.style = self.style.remove_modifier(Modifier::ITALIC),
                24 => self.style = self.style.remove_modifier(Modifier::UNDERLINED),
                27 => self.style = self.style.remove_modifier(Modifier::REVERSED),
                29 => self.style = self.style.remove_modifier(Modifier::CROSSED_OUT),
                30..=37 | 40..=47 => {
                    let fg = n < 40;
                    let index = if fg { n - 30 } else { n - 40 };
                    let colors = [
                        Color::Black,
                        Color::Red,
                        Color::Green,
                        Color::Yellow,
                        Color::Blue,
                        Color::Magenta,
                        Color::Cyan,
                        Color::Gray,
                    ];
                    self.set_color(fg, colors[index as usize]);
                }
                90..=97 | 100..=107 => {
                    let fg = n < 100;
                    let index = if fg { n - 90 } else { n - 100 };
                    let colors = [
                        Color::DarkGray,
                        Color::LightRed,
                        Color::LightGreen,
                        Color::LightYellow,
                        Color::LightBlue,
                        Color::LightMagenta,
                        Color::LightCyan,
                        Color::White,
                    ];
                    self.set_color(fg, colors[index as usize]);
                }
                39 => self.style = self.style.fg(Color::Reset),
                49 => self.style = self.style.bg(Color::Reset),
                38 | 48 => {
                    let extended: Vec<u16> = if group.len() > 1 {
                        group[1..].to_vec()
                    } else {
                        groups[i + 1..].iter().take(4).map(|p| p[0]).collect()
                    };
                    let (color, used) = match extended.as_slice() {
                        [5, index, ..] if *index <= 255 => (Some(Color::Indexed(*index as u8)), 2),
                        [2, r, g, b, ..]
                            if group.len() == 1 && *r <= 255 && *g <= 255 && *b <= 255 =>
                        {
                            (Some(Color::Rgb(*r as u8, *g as u8, *b as u8)), 4)
                        }
                        [2, tail @ ..] if group.len() > 1 && tail.len() >= 3 => {
                            let rgb = &tail[tail.len() - 3..];
                            (
                                rgb.iter()
                                    .all(|v| *v <= 255)
                                    .then(|| Color::Rgb(rgb[0] as u8, rgb[1] as u8, rgb[2] as u8)),
                                0,
                            )
                        }
                        _ => (None, 0),
                    };
                    if let Some(color) = color {
                        self.set_color(n == 38, color);
                    }
                    if group.len() == 1 {
                        i += used;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}
pub fn parse_ansi(text: &str) -> Vec<Line<'static>> {
    let mut parsed = AnsiText::default();
    vte::Parser::new().advance(&mut parsed, text.as_bytes());
    parsed.newline();
    parsed.lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::{Color, Modifier};
    fn plain(lines: &[Line<'_>]) -> String {
        lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
    #[test]
    fn auto_wraps_known_stream_tools_but_not_tui_or_unknown_programs() {
        let lines = parse_ansi("long ordinary output with 中文 text and colors");
        for command in ["cat", "tail", "zsh", "cargo", "mvn"] {
            assert_eq!(
                classify_mode(&[command.into()], &lines),
                PreviewMode::Wrap,
                "{command}"
            );
        }
        for command in [
            "nvim",
            "htop",
            "less",
            "claude",
            "fzf",
            "unknown-app",
            "node",
        ] {
            assert_eq!(
                classify_mode(&[command.into()], &lines),
                PreviewMode::Scroll,
                "{command}"
            );
        }
        assert_eq!(classify_mode(&[], &lines), PreviewMode::Scroll);
    }
    #[test]
    fn structured_logs_wrap_but_layout_sensitive_output_keeps_columns() {
        let logs = parse_ansi(
            "2026-12-02T12:00:00 INFO started a service\n2026-12-02T12:00:01 WARN request took 20ms",
        );
        assert_eq!(
            classify_mode(&["custom-server".into()], &logs),
            PreviewMode::Wrap
        );
        let tui = parse_ansi("┌──────────────┐\n│ menu   right │\n└──────────────┘");
        assert_eq!(classify_mode(&["cat".into()], &tui), PreviewMode::Scroll);
        assert_eq!(
            classify_mode(&["claude".into()], &logs),
            PreviewMode::Scroll
        );
    }
    #[test]
    fn preview_scroll_is_bounded_and_shift_keys_do_not_become_navigation() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let mut view = PreviewView::default();
        view.set_bounds(20, 12);
        assert!(view.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT)));
        assert!(view.horizontal > 0);
        assert!(!view.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)));
        view.scroll(100, 100);
        assert_eq!((view.horizontal, view.from_bottom), (20, 12));
        view.scroll(-100, -100);
        assert_eq!((view.horizontal, view.from_bottom), (0, 0));
        view.mode = PreviewMode::Wrap;
        view.set_bounds(20, 12);
        view.scroll(20, 4);
        assert_eq!((view.horizontal, view.from_bottom), (0, 4));
    }
    #[test]
    fn changing_preview_target_resets_scroll_but_refresh_does_not() {
        let mut view = PreviewView::default();
        view.select(Some("p1".into()));
        view.set_bounds(100, 100);
        view.scroll(12, 9);
        assert!(!view.select(Some("p1".into())));
        assert_eq!((view.horizontal, view.from_bottom), (12, 9));
        view.select(Some("p2".into()));
        assert_eq!((view.horizontal, view.from_bottom), (0, 0));
    }
    #[test]
    fn stale_preview_cannot_overwrite_new_selection() {
        let mut v = PreviewView::default();
        assert!(v.select(Some("p1".into())));
        let old = v.generation;
        assert!(v.select(Some("p2".into())));
        assert!(!v.apply("p1", old, Ok(parse_ansi("old"))));
        assert!(v.lines.is_empty());
        assert!(v.apply("p2", v.generation, Ok(parse_ansi("new"))));
        assert_eq!(plain(&v.lines), "new");
    }
    #[test]
    fn same_target_refresh_does_not_clear_visible_content() {
        let mut v = PreviewView::default();
        v.select(Some("p1".into()));
        assert!(v.apply("p1", v.generation, Ok(parse_ansi("content"))));
        assert!(!v.select(Some("p1".into())));
        assert_eq!(plain(&v.lines), "content");
    }
    #[test]
    fn failed_current_preview_exposes_error_without_wrong_content() {
        let mut v = PreviewView::default();
        v.select(Some("p1".into()));
        assert!(v.apply("p1", v.generation, Err("pane_not_found".into())));
        assert_eq!(v.error.as_deref(), Some("pane_not_found"));
    }
    #[test]
    fn preserves_unicode_empty_lines_and_tabs() {
        let lines = parse_ansi("服务\n\nA\tB\r\n");
        assert_eq!(plain(&lines), "服务\n\nA       B\n");
    }
    #[test]
    fn colors_and_reset_become_styles_not_raw_escapes() {
        let lines = parse_ansi("\x1b[31;1mred\x1b[0m plain");
        assert_eq!(plain(&lines), "red plain");
        assert_eq!(lines[0].spans[0].style.fg, Some(Color::Red));
        assert!(
            lines[0].spans[0]
                .style
                .add_modifier
                .contains(Modifier::BOLD)
        );
        assert_eq!(lines[0].spans[1].style.fg, None);
    }
    #[test]
    fn truecolor_and_indexed_colors_are_supported() {
        let lines = parse_ansi("\x1b[38;2;12;34;56ma\x1b[48;5;123mb");
        assert_eq!(lines[0].spans[0].style.fg, Some(Color::Rgb(12, 34, 56)));
        assert_eq!(lines[0].spans[1].style.bg, Some(Color::Indexed(123)));
    }
    #[test]
    fn osc_dcs_and_cursor_commands_are_never_forwarded() {
        let input = "before\x1b]52;c;secret\x07\x1b]8;;https://invalid.example\x1b\\link\x1b]8;;\x1b\\\x1bPpayload\x1b\\\x1b[2Jafter";
        let lines = parse_ansi(input);
        assert_eq!(plain(&lines), "beforelinkafter");
        assert!(!plain(&lines).contains('\x1b'));
    }
}
