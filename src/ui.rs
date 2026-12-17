use crate::{
    model::Kind,
    preview::{PreviewMode, PreviewView},
    state::State,
};
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Position, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, Wrap},
};
use unicode_width::UnicodeWidthStr;
const BG: Color = Color::Rgb(26, 32, 48);
const FG: Color = Color::Rgb(192, 202, 245);
const MUTED: Color = Color::Rgb(146, 157, 187);
const ACCENT: Color = Color::Rgb(122, 162, 247);
const EDGE: Color = Color::Rgb(52, 62, 86);
#[derive(Clone, Copy, Default)]
pub struct Areas {
    pub tree: Rect,
    pub preview: Rect,
}
pub fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}
fn panel(title: &'static str) -> Block<'static> {
    Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(EDGE))
}
fn highlighted(text: &str, query: &str, base: Style) -> Vec<Span<'static>> {
    let text = clean(text);
    let chars = text.chars().collect::<Vec<_>>();
    let mut lower = String::new();
    let mut ranges = Vec::new();
    for c in &chars {
        let start = lower.len();
        lower.extend(c.to_lowercase());
        ranges.push((start, lower.len()));
    }
    let mut mask = vec![false; chars.len()];
    for word in query.to_lowercase().split_whitespace() {
        for (start, found) in lower.match_indices(word) {
            let end = start + found.len();
            for (i, (a, b)) in ranges.iter().enumerate() {
                if *a < end && *b > start {
                    mask[i] = true;
                }
            }
        }
    }
    let mut spans = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let on = mask[start];
        let mut end = start + 1;
        while end < chars.len() && mask[end] == on {
            end += 1;
        }
        spans.push(Span::styled(
            chars[start..end].iter().collect::<String>(),
            if on {
                base.fg(Color::LightYellow).add_modifier(Modifier::BOLD)
            } else {
                base
            },
        ));
        start = end;
    }
    spans
}
pub fn render(frame: &mut Frame<'_>, state: &mut State, preview: &mut PreviewView) -> Areas {
    let area = frame.area();
    frame.render_widget(Block::default().style(Style::default().bg(BG).fg(FG)), area);
    if area.width < 32 || area.height < 12 {
        frame.render_widget(
            Paragraph::new("Too small. Enlarge terminal.").style(Style::default().fg(MUTED)),
            area,
        );
        return Areas::default();
    }
    let sections = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(3),
        Constraint::Length(u16::from(state.config.status_filters)),
        Constraint::Min(3),
        Constraint::Length(2),
    ])
    .split(area);
    let panes = state
        .inventory
        .rows
        .iter()
        .filter(|n| n.kind == Kind::Pane)
        .count();
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled(
                    " Go to pane",
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("    {} panes / {} matches", panes, state.eligible().len()),
                    Style::default().fg(MUTED),
                ),
            ]),
            Line::from(" Workspace / Tab / Pane"),
        ]),
        sections[0],
    );
    let query_block = panel(if state.searching {
        " Search "
    } else {
        " Type to search "
    });
    let qi = query_block.inner(sections[1]);
    frame.render_widget(query_block, sections[1]);
    let query = clean(&state.query);
    let skip = query
        .width()
        .saturating_sub(qi.width.saturating_sub(1) as usize)
        .min(u16::MAX as usize) as u16;
    frame.render_widget(Paragraph::new(query.clone()).scroll((0, skip)), qi);
    if state.searching || !state.config.status_filters {
        frame.set_cursor_position(Position::new(
            qi.x + (query
                .width()
                .saturating_sub(skip as usize)
                .min(qi.width.saturating_sub(1) as usize) as u16),
            qi.y,
        ));
    }
    if state.config.status_filters {
        render_filters(frame, state, sections[2]);
    }
    let content = Layout::horizontal([
        Constraint::Percentage(100 - state.config.preview_width_percent),
        Constraint::Percentage(state.config.preview_width_percent),
    ])
    .split(sections[3]);
    let tree = render_tree(frame, state, content[0]);
    render_preview(frame, state, preview, content[1]);
    let idle = state.message.is_empty() && state.pending.is_empty();
    let message = if !state.message.is_empty() {
        clean(&state.message)
    } else if !state.pending.is_empty() {
        format!("Hold Ctrl: {}...", state.pending)
    } else {
        idle_hints(state.config.status_filters)
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::styled(
                "↑/↓ Select  ←/→ Workspace  Enter Jump  Esc Cancel",
                Style::default().fg(MUTED),
            ),
            Line::styled(
                message,
                if idle {
                    Style::default().fg(MUTED)
                } else {
                    Style::default().fg(ACCENT)
                },
            ),
        ]),
        sections[4],
    );
    Areas {
        tree,
        preview: content[1],
    }
}
/// Idle second status line: a terse capability overview, most useful first.
/// Filter and search keys are only listed while status filters are enabled,
/// because plain letters then trigger filters instead of searching.
fn idle_hints(status_filters: bool) -> String {
    let mut hints = vec![
        "Ctrl+codes Jump",
        "Ctrl+G Close",
        "Hover Select",
        "Click Jump",
    ];
    if status_filters {
        hints.extend(["a/b/d/i/w Filter", "/ Search"]);
    }
    hints.extend(["Wheel Preview", "Shift+Arrows Scroll"]);
    hints.join(" · ")
}
fn render_filters(frame: &mut Frame<'_>, state: &State, area: Rect) {
    let filter = state.filter.as_deref().unwrap_or("all");
    let labels = [
        ("all", "a:All"),
        ("blocked", "b:Blocked"),
        ("done", "d:Done"),
        ("idle", "i:Idle"),
        ("working", "w:Working"),
    ];
    let mut spans = labels
        .into_iter()
        .map(|(kind, label)| {
            Span::styled(
                format!(" {label} "),
                if filter == kind {
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(MUTED)
                },
            )
        })
        .collect::<Vec<_>>();
    spans.push(Span::styled(" /:Search", Style::default().fg(MUTED)));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}
fn render_tree(frame: &mut Frame<'_>, state: &mut State, area: Rect) -> Rect {
    let block = panel(" Workspace / Tab / Pane ");
    let tree = block.inner(area);
    frame.render_widget(block, area);
    let selected = state
        .selected
        .as_deref()
        .and_then(|id| state.inventory.rows.iter().position(|n| n.id == id));
    let height = tree.height as usize;
    if let Some(index) = selected {
        if index < state.scroll {
            state.scroll = index;
        } else if index >= state.scroll + height {
            state.scroll = index + 1 - height;
        }
    }
    state.scroll = state
        .scroll
        .min(state.inventory.rows.len().saturating_sub(height));
    let hint_width = state
        .inventory
        .rows
        .iter()
        .filter(|node| state.selectable(node))
        .filter_map(|node| state.hints.code(&node.id))
        .map(|code| code.len() + 1)
        .max()
        .unwrap_or(0)
        .min(tree.width.saturating_sub(1) as usize) as u16;
    let hint_right = tree.right().saturating_sub(u16::from(tree.width > 0));
    let before_hint = tree
        .width
        .saturating_sub(1)
        .saturating_sub(hint_width + u16::from(hint_width > 0));
    // One shared column layout for all rows, including parents without metadata.
    // At very narrow widths retain labels and shortcuts rather than overlapping text.
    let metadata_width = if before_hint >= 28 { 20 } else { 0 };
    let label_width = before_hint.saturating_sub(metadata_width);
    for (line, node) in state
        .inventory
        .rows
        .iter()
        .skip(state.scroll)
        .take(height)
        .enumerate()
    {
        let mut base = Style::default().fg(FG);
        if !state.matches(node) {
            base = base.fg(MUTED).add_modifier(Modifier::DIM);
        }
        if state.selected.as_deref() == Some(&node.id) {
            base = base.bg(Color::Rgb(42, 55, 82));
        }
        let prefix = format!(
            "{}{} ",
            "  ".repeat(node.depth),
            if node.kind == Kind::Pane { "·" } else { "▾" }
        );
        let mut spans = vec![Span::styled(prefix, base)];
        spans.extend(highlighted(&node.label, &state.query, base));
        if node.kind == Kind::Workspace {
            spans.extend(highlighted(
                &format!("  {}", node.branch),
                &state.query,
                base.fg(MUTED),
            ));
        }
        let row = Rect::new(tree.x, tree.y + line as u16, tree.width, 1);
        frame.render_widget(Block::default().style(base), row);
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(base),
            Rect::new(tree.x, row.y, label_width, 1),
        );
        if node.kind == Kind::Pane && metadata_width > 0 {
            let (kind, status) = if node.agent.is_empty() {
                ("terminal", "shell")
            } else {
                (node.agent.as_str(), node.status.as_str())
            };
            let type_x = tree.x + label_width + 1;
            let status_x = type_x + 12;
            frame.render_widget(
                Paragraph::new(Line::from(highlighted(kind, &state.query, base.fg(MUTED)))),
                Rect::new(type_x, row.y, 11, 1),
            );
            frame.render_widget(
                Paragraph::new(clean(status)).style(base.fg(MUTED)),
                Rect::new(status_x, row.y, 7, 1),
            );
        }
        let code = state
            .selectable(node)
            .then(|| state.hints.code(&node.id).unwrap_or(""));
        let hint = code.map(|c| format!("^{c}"));
        if let Some(hint) = hint {
            let active =
                !state.pending.is_empty() && code.is_some_and(|c| c.starts_with(&state.pending));
            let hint_style = if active {
                base.fg(Color::LightYellow).add_modifier(Modifier::BOLD)
            } else {
                base.fg(ACCENT)
            };
            frame.render_widget(
                Paragraph::new(hint)
                    .alignment(Alignment::Right)
                    .style(hint_style),
                Rect::new(hint_right - hint_width, row.y, hint_width, 1),
            );
        }
    }
    if state.inventory.rows.is_empty() {
        frame.render_widget(Paragraph::new("Loading session..."), tree);
    }
    tree
}
fn render_preview(frame: &mut Frame<'_>, state: &State, preview: &mut PreviewView, area: Rect) {
    let block = panel(" Terminal preview ");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(node) = state.selected_node() else {
        frame.render_widget(
            Paragraph::new("No matching target. Edit the search to continue.")
                .style(Style::default().fg(MUTED)),
            inner,
        );
        return;
    };
    let ws = state
        .inventory
        .node(&node.workspace)
        .map(|n| n.label.as_str())
        .unwrap_or(&node.workspace);
    let tab = node
        .tab
        .as_deref()
        .and_then(|id| state.inventory.node(id))
        .map(|n| n.label.as_str())
        .unwrap_or("");
    let location = if node.kind == Kind::Pane {
        format!(
            "{ws} / {tab} / {}",
            node.preview_pane.as_deref().unwrap_or("No pane")
        )
    } else {
        format!(
            "Active pane: {} · {ws} / {tab}",
            node.preview_pane.as_deref().unwrap_or("unavailable")
        )
    };
    let header = vec![
        Line::styled(
            clean(&format!("{} · {}", node.label, node.title)),
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ),
        Line::from(clean(&location)),
        Line::from(clean(&format!("cwd: {}", node.cwd))),
        Line::from(clean(&format!("branch: {}", node.branch))),
        Line::from(clean(
            &[node.status.as_str(), node.agent.as_str()]
                .into_iter()
                .filter(|value| !value.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
        )),
    ];
    let divider_height = u16::from(inner.height > 0);
    let footer_height = u16::from(inner.height > 2);
    let info_height = ((u32::from(inner.height) * u32::from(state.config.preview_info_percent)
        / 100) as u16)
        .max(1)
        .min(inner.height.saturating_sub(divider_height + footer_height));
    let parts = Layout::vertical([
        Constraint::Length(info_height),
        Constraint::Length(divider_height),
        Constraint::Min(0),
        Constraint::Length(footer_height),
    ])
    .split(inner);
    frame.render_widget(Paragraph::new(header), parts[0]);
    frame.render_widget(
        Block::default()
            .borders(Borders::TOP)
            .border_style(Style::default().fg(EDGE)),
        parts[1],
    );
    if let Some(error) = &preview.error {
        frame.render_widget(
            Paragraph::new(vec![
                Line::styled(
                    "Preview unavailable",
                    Style::default().fg(Color::LightYellow),
                ),
                Line::from(clean(error)),
            ]),
            parts[2],
        );
    } else if node.preview_pane.is_none() {
        frame.render_widget(Paragraph::new("No active pane available."), parts[2]);
    } else if preview.lines.is_empty() {
        frame.render_widget(
            Paragraph::new("Loading terminal preview...").style(Style::default().fg(MUTED)),
            parts[2],
        );
    } else {
        let end = preview
            .lines
            .iter()
            .rposition(|l| l.spans.iter().any(|s| !s.content.trim().is_empty()))
            .map_or(0, |i| i + 1);
        let mut paragraph = Paragraph::new(preview.lines[..end].to_vec());
        if preview.mode == PreviewMode::Wrap {
            paragraph = paragraph.wrap(Wrap { trim: false });
        }
        let visual_lines = paragraph.line_count(parts[2].width);
        let max_vertical = visual_lines
            .saturating_sub(parts[2].height as usize)
            .min(u16::MAX as usize) as u16;
        let max_horizontal = preview.lines[..end]
            .iter()
            .map(Line::width)
            .max()
            .unwrap_or(0)
            .saturating_sub(parts[2].width as usize)
            .min(u16::MAX as usize) as u16;
        preview.set_bounds(max_horizontal, max_vertical);
        let top = visual_lines
            .saturating_sub(parts[2].height as usize)
            .saturating_sub(preview.from_bottom as usize)
            .min(u16::MAX as usize) as u16;
        frame.render_widget(paragraph.scroll((top, preview.horizontal)), parts[2]);
    }
    frame.render_widget(
        Paragraph::new(if preview.mode == PreviewMode::Wrap {
            "Read-only · wrap · Shift+↑/↓ scroll"
        } else {
            "Read-only · scroll · Shift+arrows"
        })
        .style(Style::default().fg(MUTED)),
        parts[3],
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::{Config, SelectableNodes},
        model::{Inventory, tests::fixture},
    };
    use ratatui::{Terminal, backend::TestBackend};
    fn draw(w: u16, h: u16, all: bool) -> (String, Areas) {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        let mut state = State::new(
            Config {
                selectable_nodes: if all {
                    SelectableNodes::All
                } else {
                    SelectableNodes::Panes
                },
                status_filters: all,
                ..Config::default()
            },
            Inventory::from_snapshot(&fixture()).unwrap(),
            Some(if all { "w1" } else { "w1:p1" }.into()),
        );
        let mut areas = Areas::default();
        term.draw(|f| areas = render(f, &mut state, &mut PreviewView::default()))
            .unwrap();
        let text = term
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        (text, areas)
    }
    #[test]
    fn idle_hint_surfaces_codes_close_mouse_and_preview_scrolling() {
        let (s, _) = draw(140, 36, false);
        for hint in [
            "Ctrl+codes Jump",
            "Ctrl+G Close",
            "Hover Select",
            "Click Jump",
            "Wheel Preview",
            "Shift+Arrows Scroll",
        ] {
            assert!(s.contains(hint), "missing {hint}: {s}");
        }
        assert!(
            !s.contains("a/b/d/i/w"),
            "Filter keys must not be hinted while disabled"
        );
    }
    #[test]
    fn filter_and_search_keys_are_hinted_only_when_enabled() {
        let (s, _) = draw(140, 36, true);
        assert!(s.contains("a/b/d/i/w Filter"), "{s}");
        assert!(s.contains("/ Search"), "{s}");
        assert!(s.contains("Ctrl+codes Jump"), "{s}");
    }
    #[test]
    fn wide_screen_has_tree_and_read_only_preview_in_english() {
        let (s, a) = draw(140, 36, false);
        assert!(s.contains("Go to pane"));
        assert!(s.contains("Terminal preview"));
        assert!(s.contains("Read-only"));
        assert!(a.tree.x < a.preview.x);
        assert!(s.contains("api") && s.contains("server") && s.contains("terminal"));
    }
    #[test]
    fn compact_popup_keeps_tree_and_forty_percent_preview_side_by_side() {
        for width in [40, 50, 70, 140] {
            let (_, areas) = draw(width, 32, false);
            assert_eq!(areas.preview.width, width * 40 / 100);
            assert_eq!(areas.tree.y, areas.preview.y + 1);
            assert_eq!(areas.tree.right() + 1, areas.preview.x);
        }
    }
    #[test]
    fn shortcut_codes_keep_one_column_gap_from_border_even_with_long_labels() {
        for width in [50, 140] {
            let mut terminal = Terminal::new(TestBackend::new(width, 36)).unwrap();
            let mut state = State::new(
                Config::default(),
                Inventory::from_snapshot(&fixture()).unwrap(),
                None,
            );
            for node in state
                .inventory
                .rows
                .iter_mut()
                .filter(|n| n.kind == Kind::Pane)
            {
                node.label =
                    "a very long repeated pane title that must not overwrite the code".into();
            }
            let mut areas = Areas::default();
            terminal
                .draw(|frame| areas = render(frame, &mut state, &mut PreviewView::default()))
                .unwrap();
            let buffer = terminal.backend().buffer();
            for (row, node) in state
                .inventory
                .rows
                .iter()
                .enumerate()
                .filter(|(_, n)| state.selectable(n))
            {
                let hint = format!("^{}", state.hints.code(&node.id).unwrap());
                let y = areas.tree.y + row as u16;
                let hint_end = areas.tree.right() - 1;
                let actual = (hint_end - hint.len() as u16..hint_end)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>();
                assert_eq!(actual, hint, "Code must end one column before the border");
                assert_eq!(buffer[(hint_end, y)].symbol(), " ");
                assert_eq!(buffer[(areas.tree.right(), y)].symbol(), "│");
            }
        }
    }
    #[test]
    fn parent_preview_is_explicitly_labelled() {
        let (s, _) = draw(140, 36, true);
        assert!(s.contains("Active pane: w1:p2"));
        assert!(s.contains("a:All") && s.contains("b:Blocked"));
    }
    #[test]
    fn configured_preview_percentage_controls_the_rendered_columns() {
        for percent in [20, 35, 70] {
            let config = Config::parse(&format!("preview_width_percent={percent}")).unwrap();
            let mut state = State::new(config, Inventory::from_snapshot(&fixture()).unwrap(), None);
            let mut terminal = Terminal::new(TestBackend::new(100, 36)).unwrap();
            let mut areas = Areas::default();
            terminal
                .draw(|frame| areas = render(frame, &mut state, &mut PreviewView::default()))
                .unwrap();
            assert_eq!(areas.preview.width, percent);
            assert_eq!(areas.tree.width + 2, 100 - percent);
        }
    }
    #[test]
    fn pane_rows_omit_tab_and_ids_and_align_type_status_columns() {
        let mut state = State::new(
            Config::default(),
            Inventory::from_snapshot(&fixture()).unwrap(),
            None,
        );
        let mut terminal = Terminal::new(TestBackend::new(160, 36)).unwrap();
        let mut areas = Areas::default();
        terminal
            .draw(|frame| areas = render(frame, &mut state, &mut PreviewView::default()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let mut columns = Vec::new();
        for (row, node) in state.inventory.rows.iter().enumerate() {
            let text = (areas.tree.x..areas.tree.right())
                .map(|x| buffer[(x, areas.tree.y + row as u16)].symbol())
                .collect::<String>();
            if node.kind != Kind::Workspace {
                assert!(!text.contains(&node.id), "Unexpected opaque ID: {text}");
            }
            if node.kind != Kind::Pane {
                continue;
            }
            assert!(
                !text.contains("server") && !text.contains("tests"),
                "Repeated tab: {text}"
            );
            let (kind, status) = if node.agent.is_empty() {
                ("terminal", "shell")
            } else {
                (node.agent.as_str(), node.status.as_str())
            };
            columns.push((
                text[..text.rfind(kind).expect("type column")].width(),
                text[..text.rfind(status).expect("status column")].width(),
            ));
        }
        assert_eq!(columns.len(), 3);
        assert!(
            columns.windows(2).all(|p| p[0] == p[1]),
            "Columns must align: {columns:?}"
        );
    }
    #[test]
    fn preview_info_has_configurable_height_and_a_divider_before_content() {
        for percent in [15, 35] {
            let config = Config::parse(&format!("preview_info_percent={percent}")).unwrap();
            let mut state = State::new(
                config,
                Inventory::from_snapshot(&fixture()).unwrap(),
                Some("w1:p1".into()),
            );
            let mut preview = PreviewView {
                lines: vec![Line::raw("SNAPSHOT_MARKER")],
                ..PreviewView::default()
            };
            let mut terminal = Terminal::new(TestBackend::new(160, 60)).unwrap();
            let mut areas = Areas::default();
            terminal
                .draw(|frame| areas = render(frame, &mut state, &mut preview))
                .unwrap();
            let inner = panel(" Terminal preview ").inner(areas.preview);
            let info_height = (u32::from(inner.height) * percent / 100) as u16;
            let buffer = terminal.backend().buffer();
            assert_eq!(buffer[(inner.x, inner.y + info_height)].symbol(), "─");
            let line = (inner.x..inner.right())
                .map(|x| buffer[(x, inner.y + info_height + 1)].symbol())
                .collect::<String>();
            assert!(
                line.starts_with("SNAPSHOT_MARKER"),
                "Preview must start after the separator: {line}"
            );
        }
    }
    #[test]
    fn preview_branch_has_its_own_visible_information_line() {
        for percent in [15, 35] {
            let mut state = State::new(
                Config {
                    preview_info_percent: percent,
                    ..Config::default()
                },
                Inventory::from_snapshot(&fixture()).unwrap(),
                Some("w1:p2".into()),
            );
            let mut terminal = Terminal::new(TestBackend::new(160, 36)).unwrap();
            let mut areas = Areas::default();
            terminal
                .draw(|frame| areas = render(frame, &mut state, &mut PreviewView::default()))
                .unwrap();
            let inner = panel(" Terminal preview ").inner(areas.preview);
            let height = (u32::from(inner.height) * u32::from(percent) / 100) as u16;
            let buffer = terminal.backend().buffer();
            let info = (inner.y..inner.y + height)
                .map(|y| {
                    (inner.x..inner.right())
                        .map(|x| buffer[(x, y)].symbol())
                        .collect::<String>()
                })
                .collect::<Vec<_>>();
            assert!(
                info.iter().any(|line| line.trim() == "branch: feat/login"),
                "Branch must occupy its own visible info row: {info:?}"
            );
        }
    }
    #[test]
    fn unknown_status_without_agent_has_no_trailing_separator() {
        let mut inventory = Inventory::from_snapshot(&fixture()).unwrap();
        let node = inventory.rows.iter_mut().find(|n| n.id == "w1:p1").unwrap();
        node.status = "unknown".into();
        node.agent.clear();
        let mut state = State::new(
            Config {
                preview_info_percent: 35,
                ..Config::default()
            },
            inventory,
            Some("w1:p1".into()),
        );
        let mut terminal = Terminal::new(TestBackend::new(160, 60)).unwrap();
        let mut areas = Areas::default();
        terminal
            .draw(|frame| areas = render(frame, &mut state, &mut PreviewView::default()))
            .unwrap();
        let inner = panel(" Terminal preview ").inner(areas.preview);
        let buffer = terminal.backend().buffer();
        let line = (inner.x..inner.right())
            .map(|x| buffer[(x, inner.y + 4)].symbol())
            .collect::<String>();
        assert_eq!(line.trim(), "unknown");
    }
    #[test]
    fn wrapped_preview_can_show_the_right_tail_of_a_very_long_text_line() {
        let mut state = State::new(
            Config::default(),
            Inventory::from_snapshot(&fixture()).unwrap(),
            Some("w1:p1".into()),
        );
        let mut preview = PreviewView {
            mode: crate::preview::PreviewMode::Wrap,
            lines: crate::preview::parse_ansi(&format!("{}RIGHT_EDGE", "word ".repeat(150))),
            ..PreviewView::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal
            .draw(|frame| {
                render(frame, &mut state, &mut preview);
            })
            .unwrap();
        let text = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        assert!(
            text.contains("RIGHT_EDGE"),
            "Wrap must count visual lines before tail clipping"
        );
    }
    #[test]
    fn horizontally_scrolled_preview_can_show_the_hidden_right_edge() {
        let mut state = State::new(
            Config::default(),
            Inventory::from_snapshot(&fixture()).unwrap(),
            Some("w1:p1".into()),
        );
        let mut preview = PreviewView {
            horizontal: 100,
            lines: crate::preview::parse_ansi(&format!("{}RIGHT_EDGE", "A".repeat(100))),
            ..PreviewView::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal
            .draw(|frame| {
                render(frame, &mut state, &mut preview);
            })
            .unwrap();
        let text = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        assert!(text.contains("RIGHT_EDGE"));
    }
    #[test]
    fn wrapping_preserves_unicode_and_ansi_color_on_the_right_tail() {
        let mut state = State::new(
            Config::default(),
            Inventory::from_snapshot(&fixture()).unwrap(),
            Some("w1:p1".into()),
        );
        let mut preview = PreviewView {
            mode: PreviewMode::Wrap,
            lines: crate::preview::parse_ansi(&format!(
                "{}\n\x1b[32m尾部中文END\x1b[0m",
                "中文 ".repeat(100)
            )),
            ..PreviewView::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        let mut areas = Areas::default();
        terminal
            .draw(|frame| areas = render(frame, &mut state, &mut preview))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let text = buffer
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(text.contains("END"));
        let mut green_tail = false;
        for y in areas.preview.y..areas.preview.bottom() {
            for x in areas.preview.x..areas.preview.right() {
                if buffer[(x, y)].symbol() == "尾" {
                    green_tail = buffer[(x, y)].fg == Color::Green
                        && buffer[(x + 2, y)].symbol() == "部"
                        && buffer[(x + 4, y)].symbol() == "中"
                        && buffer[(x + 6, y)].symbol() == "文"
                        && buffer[(x + 8, y)].symbol() == "E";
                }
            }
        }
        assert!(green_tail, "Wrapping must retain the source SGR color");
    }
    #[test]
    fn tiny_dimensions_do_not_panic() {
        for (w, h) in [(0, 0), (1, 1), (20, 5), (33, 12)] {
            let (s, _) = draw(w, h, false);
            if w == 20 {
                assert!(s.contains("Too small"));
            }
        }
    }
}
