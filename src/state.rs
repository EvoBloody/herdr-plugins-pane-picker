use crate::{
    config::{Config, SelectableNodes},
    hints::Hints,
    model::{Inventory, Kind, Node},
};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

#[derive(Debug)]
pub enum Action {
    Focus(Box<Node>),
    Quit,
}
#[derive(Debug)]
pub struct State {
    pub config: Config,
    pub inventory: Inventory,
    pub selected: Option<String>,
    pub query: String,
    pub filter: Option<String>,
    pub searching: bool,
    pub pending: String,
    pub hints: Hints,
    pub message: String,
    pub scroll: usize,
}
impl State {
    pub fn new(config: Config, inventory: Inventory, preferred: Option<String>) -> Self {
        let mut state = Self {
            hints: Hints::new(config.status_filters),
            config,
            selected: preferred.or_else(|| inventory.focused_pane.clone()),
            inventory: Inventory::default(),
            query: String::new(),
            filter: None,
            searching: false,
            pending: String::new(),
            message: String::new(),
            scroll: 0,
        };
        state.update_inventory(inventory);
        state
    }
    pub fn selectable(&self, node: &Node) -> bool {
        self.config.selectable_nodes == SelectableNodes::All || node.kind == Kind::Pane
    }
    pub fn matches(&self, node: &Node) -> bool {
        self.inventory.matches(node, &self.query)
            && self.filter.as_ref().is_none_or(|f| node.status == *f)
    }
    pub fn eligible(&self) -> Vec<usize> {
        self.inventory
            .rows
            .iter()
            .enumerate()
            .filter(|(_, n)| self.selectable(n) && self.matches(n))
            .map(|(i, _)| i)
            .collect()
    }
    pub fn selected_node(&self) -> Option<&Node> {
        self.selected
            .as_deref()
            .and_then(|id| self.inventory.node(id))
    }
    fn reconcile(&mut self) {
        let valid = self.eligible();
        if !valid
            .iter()
            .any(|&i| Some(self.inventory.rows[i].id.as_str()) == self.selected.as_deref())
        {
            self.selected = valid.first().map(|&i| self.inventory.rows[i].id.clone());
        }
    }
    pub fn update_inventory(&mut self, inventory: Inventory) {
        self.inventory = inventory;
        let ids = self
            .inventory
            .rows
            .iter()
            .filter(|n| self.selectable(n))
            .map(|n| n.id.clone())
            .collect::<Vec<_>>();
        self.hints.sync(&ids);
        self.reconcile();
    }
    fn move_selection(&mut self, delta: isize) {
        let valid = self.eligible();
        if valid.is_empty() {
            return;
        }
        let position = valid
            .iter()
            .position(|&i| Some(self.inventory.rows[i].id.as_str()) == self.selected.as_deref())
            .unwrap_or(0);
        let next = position.saturating_add_signed(delta).min(valid.len() - 1);
        self.selected = Some(self.inventory.rows[valid[next]].id.clone());
    }
    fn move_workspace(&mut self, right: bool) {
        let Some(current) = self.selected_node().map(|n| n.workspace.clone()) else {
            return;
        };
        let valid = self.eligible();
        let mut groups = Vec::<String>::new();
        for &i in &valid {
            let ws = &self.inventory.rows[i].workspace;
            if groups.last() != Some(ws) {
                groups.push(ws.clone());
            }
        }
        let Some(position) = groups.iter().position(|id| *id == current) else {
            return;
        };
        let next = if right {
            position.checked_add(1)
        } else {
            position.checked_sub(1)
        };
        if let Some(group) = next.and_then(|i| groups.get(i))
            && let Some(&index) = valid
                .iter()
                .find(|&&i| self.inventory.rows[i].workspace == *group)
        {
            self.selected = Some(self.inventory.rows[index].id.clone());
        }
    }
    pub fn handle(&mut self, key: KeyEvent) -> Option<Action> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            if let KeyCode::Char(c) = key.code {
                let c = c.to_ascii_lowercase();
                if c == 'c' || c == 'g' {
                    return Some(Action::Quit);
                }
                if !self.hints.candidate_letters().contains(c) {
                    if !self.pending.is_empty() {
                        self.pending.clear();
                        self.message = String::from("No matching shortcut. Search unchanged.");
                    }
                    return None;
                }
                self.pending.push(c);
                let candidates = self
                    .eligible()
                    .into_iter()
                    .filter_map(|i| {
                        let node = &self.inventory.rows[i];
                        self.hints
                            .code(&node.id)
                            .filter(|code| code.starts_with(&self.pending))
                            .map(|code| (node.clone(), code.to_owned()))
                    })
                    .collect::<Vec<_>>();
                if let Some((node, _)) = candidates.iter().find(|(_, code)| *code == self.pending) {
                    self.selected = Some(node.id.clone());
                    self.pending.clear();
                    return Some(Action::Focus(Box::new(node.clone())));
                }
                if candidates.is_empty() {
                    self.pending.clear();
                    self.message = String::from("No matching shortcut. Search unchanged.");
                } else {
                    self.message = format!("Hold Ctrl: {}...", self.pending);
                }
            }
            return None;
        }
        if key.modifiers.intersects(
            KeyModifiers::ALT | KeyModifiers::SUPER | KeyModifiers::HYPER | KeyModifiers::META,
        ) {
            return None;
        }
        match key.code {
            KeyCode::Esc => {
                if !self.pending.is_empty() {
                    self.pending.clear();
                    self.message.clear();
                } else if !self.query.is_empty() {
                    self.query.clear();
                    self.searching = false;
                    self.reconcile();
                } else if self.searching {
                    self.searching = false;
                } else {
                    return Some(Action::Quit);
                }
            }
            KeyCode::Enter => {
                if self
                    .selected_node()
                    .is_some_and(|n| self.matches(n) && self.selectable(n))
                {
                    return self
                        .selected_node()
                        .cloned()
                        .map(Box::new)
                        .map(Action::Focus);
                }
            }
            KeyCode::Up => {
                self.pending.clear();
                self.move_selection(-1);
            }
            KeyCode::Down => {
                self.pending.clear();
                self.move_selection(1);
            }
            KeyCode::Left => {
                self.pending.clear();
                self.move_workspace(false);
            }
            KeyCode::Right => {
                self.pending.clear();
                self.move_workspace(true);
            }
            KeyCode::PageUp => self.move_selection(-10),
            KeyCode::PageDown => self.move_selection(10),
            KeyCode::Backspace => {
                self.pending.clear();
                self.query.pop();
                if self.query.is_empty() {
                    self.filter = None;
                }
                self.reconcile();
            }
            KeyCode::Char(c) if !c.is_control() => {
                self.pending.clear();
                self.message.clear();
                if self.config.status_filters && !self.searching {
                    if c == '/' {
                        self.searching = true;
                        self.filter = None;
                        self.reconcile();
                        return None;
                    }
                    if let Some(status) = match c {
                        'a' => Some(None),
                        'b' => Some(Some("blocked")),
                        'd' => Some(Some("done")),
                        'i' => Some(Some("idle")),
                        'w' => Some(Some("working")),
                        _ => None,
                    } {
                        self.filter = status.map(str::to_owned);
                        self.query.clear();
                        self.reconcile();
                        return None;
                    }
                }
                self.paste(&c.to_string());
            }
            _ => {}
        }
        None
    }
    pub fn paste(&mut self, text: &str) {
        self.pending.clear();
        self.filter = None;
        self.searching = true;
        self.message.clear();
        self.query.extend(
            text.chars()
                .filter(|c| !c.is_control())
                .take(4096usize.saturating_sub(self.query.chars().count())),
        );
        self.reconcile();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::fixture;
    fn state(all: bool, filters: bool) -> State {
        State::new(
            Config {
                selectable_nodes: if all {
                    SelectableNodes::All
                } else {
                    SelectableNodes::Panes
                },
                status_filters: filters,
                ..Config::default()
            },
            Inventory::from_snapshot(&fixture()).unwrap(),
            Some("w1:p1".into()),
        )
    }
    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }
    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }
    #[test]
    fn modes_change_eligible_nodes_not_tree_structure() {
        let a = state(false, false);
        let b = state(true, false);
        assert_eq!(a.eligible().len(), 3);
        assert_eq!(b.eligible().len(), 7);
        assert_eq!(a.inventory.rows.len(), b.inventory.rows.len());
    }
    #[test]
    fn arrows_skip_headers_and_workspaces_do_not_wrap() {
        let mut s = state(false, false);
        s.handle(key(KeyCode::Down));
        assert_eq!(s.selected.as_deref(), Some("w1:p2"));
        s.handle(key(KeyCode::Right));
        assert_eq!(s.selected.as_deref(), Some("w2:p1"));
        s.handle(key(KeyCode::Right));
        assert_eq!(s.selected.as_deref(), Some("w2:p1"));
        s.handle(key(KeyCode::Left));
        assert_eq!(s.selected.as_deref(), Some("w1:p1"));
    }
    #[test]
    fn text_is_append_only_and_left_changes_workspace_not_cursor() {
        let mut s = state(false, false);
        for c in "web".chars() {
            s.handle(key(KeyCode::Char(c)));
        }
        assert_eq!(s.query, "web");
        assert_eq!(s.selected.as_deref(), Some("w2:p1"));
        s.handle(key(KeyCode::Left));
        assert_eq!(s.query, "web");
        s.handle(key(KeyCode::Backspace));
        assert_eq!(s.query, "we");
    }
    #[test]
    fn enabled_filters_and_search_are_mutually_exclusive() {
        let mut s = state(false, true);
        s.handle(key(KeyCode::Char('b')));
        assert_eq!(s.filter.as_deref(), Some("blocked"));
        assert!(s.query.is_empty());
        assert_eq!(s.selected.as_deref(), Some("w1:p2"));
        s.handle(key(KeyCode::Char('/')));
        for c in "web".chars() {
            s.handle(key(KeyCode::Char(c)));
        }
        assert_eq!(s.query, "web");
        assert!(s.filter.is_none());
    }
    #[test]
    fn disabled_filters_allow_all_letters_as_search_text() {
        let mut s = state(false, false);
        for c in "abdiw".chars() {
            s.handle(key(KeyCode::Char(c)));
        }
        assert_eq!(s.query, "abdiw");
        assert!(s.filter.is_none());
    }
    #[test]
    fn empty_matches_cannot_jump() {
        let mut s = state(false, false);
        s.paste("not-present");
        assert!(s.eligible().is_empty());
        assert!(s.handle(key(KeyCode::Enter)).is_none());
        assert!(s.selected.is_none());
    }
    #[test]
    fn esc_clears_query_then_quits() {
        let mut s = state(false, false);
        s.paste("api");
        assert!(s.handle(key(KeyCode::Esc)).is_none());
        assert!(s.query.is_empty());
        assert!(matches!(s.handle(key(KeyCode::Esc)), Some(Action::Quit)));
    }
    #[test]
    fn excluded_control_letter_cancels_a_real_multi_letter_prefix() {
        let mut snapshot = fixture();
        let template = snapshot["panes"][0].clone();
        for number in 10..60 {
            let mut pane = template.clone();
            pane["pane_id"] = serde_json::json!(format!("w1:p{number}"));
            snapshot["panes"].as_array_mut().unwrap().push(pane);
        }
        let mut s = State::new(
            Config {
                selectable_nodes: SelectableNodes::Panes,
                status_filters: true,
                ..Config::default()
            },
            Inventory::from_snapshot(&snapshot).unwrap(),
            None,
        );
        s.paste("api");
        let (target, code) = s
            .hints
            .codes
            .iter()
            .find(|(id, code)| code.len() >= 2 && id.starts_with("w1:"))
            .map(|(id, code)| (id.clone(), code.clone()))
            .unwrap();
        let mut letters = code.chars();
        let first = letters.next().unwrap();
        assert!(s.handle(ctrl(first)).is_none());
        assert_eq!(s.pending, first.to_string());
        assert!(s.handle(ctrl('b')).is_none());
        assert!(
            s.pending.is_empty(),
            "Excluded Ctrl+B must discard the prefix"
        );
        assert_eq!(s.query, "api");
        assert!(s.message.contains("shortcut"));
        for letter in letters {
            assert!(!matches!(s.handle(ctrl(letter)), Some(Action::Focus(n)) if n.id == target));
        }
    }
    #[test]
    fn full_ctrl_code_jumps_to_the_exact_node() {
        let mut s = state(false, false);
        let code = s.hints.code("w1:p2").unwrap().to_owned();
        let mut result = None;
        for c in code.chars() {
            result = s.handle(ctrl(c));
        }
        assert!(matches!(result,Some(Action::Focus(n)) if n.id=="w1:p2"));
    }
    #[test]
    fn regular_letters_do_not_complete_ctrl_hints() {
        let mut s = state(false, false);
        s.pending = "d".into();
        let action = s.handle(key(KeyCode::Char('s')));
        assert!(action.is_none());
        assert_eq!(s.query, "s");
        assert!(s.pending.is_empty());
    }
    #[test]
    fn vanished_selected_node_is_reconciled_without_wrong_target() {
        let mut s = state(false, false);
        s.selected = Some("w1:p2".into());
        let mut f = fixture();
        f["panes"]
            .as_array_mut()
            .unwrap()
            .retain(|p| p["pane_id"] != "w1:p2");
        s.update_inventory(Inventory::from_snapshot(&f).unwrap());
        assert_eq!(s.selected.as_deref(), Some("w1:p1"));
    }
    #[test]
    fn filter_only_navigation_and_paste_preserve_hint_mapping() {
        let mut s = state(false, true);
        let before = s.hints.codes.clone();
        s.handle(key(KeyCode::Char('w')));
        assert_eq!(s.eligible().len(), 1);
        s.paste("服务");
        assert_eq!(s.query, "服务");
        assert!(s.filter.is_none());
        assert_eq!(s.hints.codes, before);
    }
    #[test]
    fn all_mode_accepts_parent_as_parent_not_as_another_pane() {
        let mut s = state(true, false);
        s.selected = Some("w1:t1".into());
        assert!(
            matches!(s.handle(key(KeyCode::Enter)),Some(Action::Focus(n)) if n.kind==Kind::Tab && n.id=="w1:t1")
        );
    }
}
