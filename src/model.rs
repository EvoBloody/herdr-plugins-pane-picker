use anyhow::{Context, Result};
use serde_json::Value;
use std::{collections::HashMap, fs, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Workspace,
    Tab,
    Pane,
}
#[derive(Debug, Clone)]
pub struct Node {
    pub id: String,
    pub kind: Kind,
    pub depth: usize,
    pub workspace: String,
    pub tab: Option<String>,
    pub label: String,
    pub title: String,
    pub status: String,
    pub cwd: String,
    pub branch: String,
    pub agent: String,
    pub preview_pane: Option<String>,
    pub search_fields: Vec<String>,
}
#[derive(Debug, Clone, Default)]
pub struct Inventory {
    pub rows: Vec<Node>,
    pub focused_pane: Option<String>,
}
impl Inventory {
    pub fn from_snapshot(snapshot: &Value) -> Result<Self> {
        let array = |key| {
            snapshot
                .get(key)
                .and_then(Value::as_array)
                .with_context(|| format!("Invalid session snapshot: missing {key} array"))
        };
        let mut workspaces = array("workspaces")?.iter().collect::<Vec<_>>();
        let tabs = array("tabs")?;
        let panes = array("panes")?;
        let agents = snapshot["agents"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let layouts = snapshot["layouts"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let agents: HashMap<&str, &Value> = agents
            .iter()
            .filter_map(|a| a["pane_id"].as_str().map(|id| (id, a)))
            .collect();
        workspaces.sort_by_key(|w| w["number"].as_u64().unwrap_or(0));
        let mut out = Self {
            rows: Vec::new(),
            focused_pane: snapshot["focused_pane_id"].as_str().map(str::to_owned),
        };
        for ws in workspaces {
            let wid = required(ws, "workspace_id")?;
            let mut ws_tabs = tabs
                .iter()
                .filter(|t| s(t, "workspace_id") == wid)
                .collect::<Vec<_>>();
            ws_tabs.sort_by_key(|t| t["number"].as_u64().unwrap_or(0));
            let wi = out.rows.len();
            out.rows.push(Node {
                id: wid.clone(),
                kind: Kind::Workspace,
                depth: 0,
                workspace: wid.clone(),
                tab: None,
                label: first(&[s(ws, "label"), wid.clone()]),
                title: String::new(),
                status: s(ws, "agent_status"),
                cwd: String::new(),
                branch: s(&ws["worktree"], "branch"),
                agent: String::new(),
                preview_pane: None,
                search_fields: vec![s(ws, "label"), s(&ws["worktree"], "branch")],
            });
            for tab in ws_tabs {
                let tid = required(tab, "tab_id")?;
                let tab_panes = panes
                    .iter()
                    .filter(|p| s(p, "tab_id") == tid && s(p, "workspace_id") == wid)
                    .collect::<Vec<_>>();
                let active = layouts
                    .iter()
                    .find(|l| s(l, "tab_id") == tid)
                    .and_then(|l| l["focused_pane_id"].as_str())
                    .map(str::to_owned)
                    .or_else(|| {
                        tab_panes
                            .iter()
                            .find(|p| p["focused"].as_bool() == Some(true))
                            .map(|p| s(p, "pane_id"))
                    })
                    .or_else(|| (tab_panes.len() == 1).then(|| s(tab_panes[0], "pane_id")));
                let ti = out.rows.len();
                out.rows.push(Node {
                    id: tid.clone(),
                    kind: Kind::Tab,
                    depth: 1,
                    workspace: wid.clone(),
                    tab: Some(tid.clone()),
                    label: first(&[s(tab, "label"), tid.clone()]),
                    title: String::new(),
                    status: s(tab, "agent_status"),
                    cwd: String::new(),
                    branch: out.rows[wi].branch.clone(),
                    agent: String::new(),
                    preview_pane: None,
                    search_fields: vec![
                        s(ws, "label"),
                        s(tab, "label"),
                        s(&ws["worktree"], "branch"),
                    ],
                });
                let pane_count = tab_panes.len();
                for (index, pane) in tab_panes.into_iter().enumerate() {
                    let pid = required(pane, "pane_id")?;
                    let a = agents.get(pid.as_str()).copied().unwrap_or(&Value::Null);
                    let title = first(&[
                        s(pane, "title"),
                        s(a, "title"),
                        s(pane, "terminal_title_stripped"),
                        s(a, "terminal_title_stripped"),
                        s(pane, "terminal_title"),
                        s(a, "terminal_title"),
                    ]);
                    let label = native_pane_label(pane, a, index, pane_count);
                    let cwd = first(&[s(pane, "foreground_cwd"), s(pane, "cwd")]);
                    let branch = first(&[
                        out.rows[wi].branch.clone(),
                        git_branch(&cwd).unwrap_or_default(),
                    ]);
                    let agent = first(&[
                        s(a, "agent"),
                        s(pane, "agent"),
                        s(a, "display_agent"),
                        s(pane, "display_agent"),
                    ]);
                    let fields = vec![
                        s(ws, "label"),
                        s(tab, "label"),
                        s(pane, "label"),
                        s(a, "name"),
                        label.clone(),
                        title.clone(),
                        // Display priority must not hide other searchable titles.
                        s(pane, "title"),
                        s(a, "title"),
                        s(pane, "terminal_title_stripped"),
                        s(a, "terminal_title_stripped"),
                        s(pane, "terminal_title"),
                        s(a, "terminal_title"),
                        cwd.clone(),
                        s(pane, "cwd"),
                        branch.clone(),
                        agent.clone(),
                        s(a, "display_agent"),
                        s(pane, "display_agent"),
                        pid.clone(),
                    ];
                    let node = Node {
                        id: pid.clone(),
                        kind: Kind::Pane,
                        depth: 2,
                        workspace: wid.clone(),
                        tab: Some(tid.clone()),
                        label,
                        title,
                        status: first(&[
                            s(a, "agent_status"),
                            s(pane, "agent_status"),
                            String::from("unknown"),
                        ]),
                        cwd,
                        branch,
                        agent,
                        preview_pane: Some(pid.clone()),
                        search_fields: fields,
                    };
                    if active.as_deref() == Some(pid.as_str()) {
                        copy_overview(&mut out.rows[ti], &node);
                        if s(ws, "active_tab_id") == tid {
                            copy_overview(&mut out.rows[wi], &node);
                        }
                    }
                    out.rows.push(node);
                }
            }
        }
        Ok(out)
    }
    pub fn matches(&self, node: &Node, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        let words = query.split_whitespace().collect::<Vec<_>>();
        words.is_empty()
            || node.search_fields.iter().any(|f| {
                let f = f.to_lowercase();
                words.iter().all(|word| f.contains(word))
            })
    }
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.rows.iter().find(|n| n.id == id)
    }
}
// Keep native pane-name priority without repeating its tab decoration: the
// surrounding tree already supplies workspace/tab context. Raw shell titles
// remain searchable and available in the overview, never a terminal-name fallback.
fn native_pane_label(pane: &Value, agent: &Value, index: usize, pane_count: usize) -> String {
    let name = pane["label"].as_str().or_else(|| agent["name"].as_str());
    let kind = agent["agent"]
        .as_str()
        .or_else(|| agent["display_agent"].as_str());
    let title = agent["title"]
        .as_str()
        .or_else(|| agent["terminal_title_stripped"].as_str());
    let label = name.or(title).or(kind).unwrap_or("terminal");
    if pane_count == 1 {
        label.to_owned()
    } else {
        format!("{label} · {}", index + 1)
    }
}
fn s(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or("").to_owned()
}
fn required(v: &Value, key: &str) -> Result<String> {
    v[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .with_context(|| format!("Invalid session snapshot: missing {key}"))
}
fn first(values: &[String]) -> String {
    values
        .iter()
        .find(|s| !s.is_empty())
        .cloned()
        .unwrap_or_default()
}
fn copy_overview(parent: &mut Node, pane: &Node) {
    parent.preview_pane = pane.preview_pane.clone();
    parent.cwd = pane.cwd.clone();
    parent.title = pane.title.clone();
    parent.status = pane.status.clone();
    parent.agent = pane.agent.clone();
    if parent.branch.is_empty() {
        parent.branch = pane.branch.clone();
        parent.search_fields.push(pane.branch.clone());
    }
}
fn small_file(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 8192 {
        return None;
    }
    fs::read_to_string(path).ok()
}
fn git_branch(cwd: &str) -> Option<String> {
    let cwd = Path::new(cwd);
    if !cwd.is_absolute() {
        return None;
    }
    for dir in cwd.ancestors() {
        let git = dir.join(".git");
        let git_dir = if git.is_dir() {
            git
        } else if let Some(pointer) = small_file(&git) {
            dir.join(pointer.trim().strip_prefix("gitdir: ")?)
        } else {
            continue;
        };
        let head = small_file(&git_dir.join("HEAD"))?;
        return Some(
            head.trim()
                .strip_prefix("ref: refs/heads/")
                .map(str::to_owned)
                .unwrap_or_else(|| head.trim().chars().take(12).collect()),
        );
    }
    None
}
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;
    pub fn fixture() -> Value {
        json!({"workspaces":[{"workspace_id":"w1","number":1,"label":"api","active_tab_id":"w1:t1","worktree":{"branch":"feat/login"}},{"workspace_id":"w2","number":2,"label":"web","active_tab_id":"w2:t1"}],"tabs":[{"tab_id":"w1:t1","workspace_id":"w1","number":1,"label":"server"},{"tab_id":"w2:t1","workspace_id":"w2","number":1,"label":"tests"}],"panes":[{"pane_id":"w1:p1","workspace_id":"w1","tab_id":"w1:t1","label":"terminal","cwd":"/repo/api","agent_status":"working","terminal_title_stripped":"后端服务"},{"pane_id":"w1:p2","workspace_id":"w1","tab_id":"w1:t1","label":"terminal","cwd":"/repo/logs","foreground_cwd":"/work/runtime","agent_status":"blocked"},{"pane_id":"w2:p1","workspace_id":"w2","tab_id":"w2:t1","label":"terminal","cwd":"/repo/web","agent_status":"idle"}],"layouts":[{"tab_id":"w1:t1","focused_pane_id":"w1:p2"},{"tab_id":"w2:t1","focused_pane_id":"w2:p1"}],"agents":[{"pane_id":"w1:p2","agent":"test-agent","display_agent":"Demo Agent","title":"validation output","agent_status":"blocked"}],"focused_pane_id":"w1:p1"})
    }
    #[test]
    fn single_tab_keeps_three_levels_and_duplicate_labels_keep_ids() {
        let i = Inventory::from_snapshot(&fixture()).unwrap();
        assert_eq!(
            i.rows.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
            ["w1", "w1:t1", "w1:p1", "w1:p2", "w2", "w2:t1", "w2:p1"]
        );
        assert_eq!(i.node("w1:p2").unwrap().depth, 2);
    }
    #[test]
    fn parents_preview_their_actual_active_pane() {
        let i = Inventory::from_snapshot(&fixture()).unwrap();
        for id in ["w1", "w1:t1"] {
            assert_eq!(i.node(id).unwrap().preview_pane.as_deref(), Some("w1:p2"));
        }
    }
    #[test]
    fn search_matches_names_paths_titles_agents_branch_and_inherited_context() {
        let i = Inventory::from_snapshot(&fixture()).unwrap();
        let p = i.node("w1:p2").unwrap();
        for q in [
            "API",
            "server",
            "feat/login",
            "runtime",
            "/repo/logs",
            "test-agent",
            "Demo Agent",
            "validation output",
            "w1:p2",
        ] {
            assert!(i.matches(p, q), "{q}");
        }
        assert!(i.matches(i.node("w1:p1").unwrap(), "后端"));
        assert!(!i.matches(p, "api runtime"));
        assert!(!i.matches(p, "not-present"));
    }
    #[test]
    fn independent_titles_remain_searchable_despite_display_priority() {
        let mut snapshot = fixture();
        for (field, text) in [
            ("title", "Ticket 42"),
            ("terminal_title_stripped", "cargo watch"),
            ("terminal_title", "raw terminal"),
        ] {
            snapshot["panes"][1][field] = json!(text);
        }
        for (field, text) in [
            ("title", "agent session"),
            ("terminal_title_stripped", "agent stripped"),
            ("terminal_title", "agent raw"),
        ] {
            snapshot["agents"][0][field] = json!(text);
        }
        let inventory = Inventory::from_snapshot(&snapshot).unwrap();
        let pane = inventory.node("w1:p2").unwrap();
        assert_eq!(pane.title, "Ticket 42");
        for query in [
            "Ticket 42",
            "cargo watch",
            "raw terminal",
            "agent session",
            "agent stripped",
            "agent raw",
        ] {
            assert!(
                inventory.matches(pane, query),
                "Missing independent title: {query}"
            );
        }
    }
    #[test]
    fn non_agent_labels_follow_native_goto_without_raw_shell_titles() {
        let mut snapshot = fixture();
        snapshot["panes"][0]
            .as_object_mut()
            .unwrap()
            .remove("label");
        snapshot["panes"][0]["terminal_title_stripped"] =
            json!("sample-user@host:/Users/sample/projects/api");
        snapshot["panes"][2]
            .as_object_mut()
            .unwrap()
            .remove("label");
        snapshot["panes"][2]["terminal_title"] =
            json!("sample-user@host:/Users/sample/projects/web");
        let inventory = Inventory::from_snapshot(&snapshot).unwrap();
        assert_eq!(inventory.node("w1:p1").unwrap().label, "terminal · 1");
        assert_eq!(inventory.node("w2:p1").unwrap().label, "terminal");
        snapshot["tabs"][1]["label"] = json!("1");
        let inventory = Inventory::from_snapshot(&snapshot).unwrap();
        assert_eq!(inventory.node("w2:p1").unwrap().label, "terminal");
        snapshot["tabs"][1]["custom_label"] = json!(true);
        let inventory = Inventory::from_snapshot(&snapshot).unwrap();
        assert_eq!(inventory.node("w2:p1").unwrap().label, "terminal");
    }
    #[test]
    fn agent_and_manual_pane_names_keep_native_goto_priority() {
        let mut snapshot = fixture();
        let inventory = Inventory::from_snapshot(&snapshot).unwrap();
        assert_eq!(inventory.node("w1:p2").unwrap().label, "terminal · 2");
        snapshot["panes"][1]
            .as_object_mut()
            .unwrap()
            .remove("label");
        let inventory = Inventory::from_snapshot(&snapshot).unwrap();
        assert_eq!(
            inventory.node("w1:p2").unwrap().label,
            "validation output · 2"
        );
        snapshot["agents"][0]["name"] = json!("named-agent");
        let inventory = Inventory::from_snapshot(&snapshot).unwrap();
        assert_eq!(inventory.node("w1:p2").unwrap().label, "named-agent · 2");
    }
    #[test]
    fn missing_arrays_are_errors_not_empty_success() {
        assert!(Inventory::from_snapshot(&json!({})).is_err());
    }
    #[test]
    fn gone_parent_does_not_create_wrong_target() {
        let mut f = fixture();
        f["tabs"] = json!([]);
        let i = Inventory::from_snapshot(&f).unwrap();
        assert!(i.rows.iter().all(|n| n.kind == Kind::Workspace));
    }
}
