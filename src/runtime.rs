use crate::{
    client::Client,
    config::Config,
    model::{Inventory, Kind, Node},
    preview::{PreviewMode, PreviewView, classify_mode, parse_ansi},
    state::{Action, State},
    ui,
};
use anyhow::{Context, Result};
use crossterm::{
    cursor::{Hide, Show},
    event::{
        self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, backend::CrosstermBackend, text::Line};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    io,
    sync::{
        Arc, Condvar, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub enum Update {
    Snapshot(Result<Inventory, String>),
    Preview {
        pane: String,
        generation: u64,
        mode: PreviewMode,
        result: Result<Vec<Line<'static>>, String>,
    },
    Focused(Result<(), String>),
    FocusLost,
}
#[derive(Default)]
struct Jobs {
    snapshot: bool,
    preview: Option<(String, u64)>,
    focus: Option<Box<Node>>,
    stop: bool,
}
type Shared = Arc<(Mutex<Jobs>, Condvar)>;
enum Job {
    Snapshot,
    Preview(String, u64),
    Focus(Box<Node>),
}
pub struct Background {
    pub events: Receiver<Update>,
    sender: Sender<Update>,
    client: Client,
    shared: Shared,
    workers: Vec<JoinHandle<()>>,
    focus_watch: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
}
impl Background {
    pub fn new(client: Client) -> Self {
        let shared = Arc::new((Mutex::new(Jobs::default()), Condvar::new()));
        let (tx, events) = mpsc::channel();
        let mut workers = Vec::new();
        for metadata in [true, false] {
            let shared = Arc::clone(&shared);
            let tx = tx.clone();
            let client = client.clone();
            workers.push(thread::spawn(move || {
                let mut evidence = ProcessEvidence::default();
                while let Some(job) = next_job(&shared, metadata) {
                    if tx.send(perform(&client, job, &mut evidence)).is_err() {
                        break;
                    }
                }
            }));
        }
        Self {
            events,
            sender: tx,
            client,
            shared,
            workers,
            focus_watch: None,
            stop: Arc::new(AtomicBool::new(false)),
        }
    }
    /// Watch Herdr focus changes on a dedicated subscription: any pane being
    /// focused means the popup lost focus, so the picker should close.
    /// Unsupported servers degrade to no-op (feature silently unavailable).
    pub fn watch_focus_loss(&mut self) {
        let sender = self.sender.clone();
        let client = self.client.clone();
        let stop = Arc::clone(&self.stop);
        self.focus_watch = Some(thread::spawn(move || {
            let Some(mut stream) = client.subscribe_pane_focus() else {
                return;
            };
            while stream.recv(&stop).is_some() {
                if sender.send(Update::FocusLost).is_err() {
                    return;
                }
            }
        }));
    }
    pub fn snapshot(&self) {
        self.shared.0.lock().unwrap().snapshot = true;
        self.shared.1.notify_all();
    }
    pub fn preview(&self, pane: String, generation: u64) {
        self.shared.0.lock().unwrap().preview = Some((pane, generation));
        self.shared.1.notify_all();
    }
    pub fn focus(&self, node: Node) {
        self.shared.0.lock().unwrap().focus = Some(Box::new(node));
        self.shared.1.notify_all();
    }
}
impl Drop for Background {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.shared.0.lock().unwrap().stop = true;
        self.shared.1.notify_all();
        if let Some(watch) = self.focus_watch.take() {
            let _ = watch.join();
        }
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}
fn next_job(shared: &Shared, metadata: bool) -> Option<Job> {
    let mut jobs = shared.0.lock().unwrap();
    loop {
        if jobs.stop {
            return None;
        }
        if metadata && jobs.snapshot {
            jobs.snapshot = false;
            return Some(Job::Snapshot);
        }
        if !metadata {
            if let Some(node) = jobs.focus.take() {
                return Some(Job::Focus(node));
            }
            if let Some((pane, generation)) = jobs.preview.take() {
                return Some(Job::Preview(pane, generation));
            }
        }
        jobs = shared.1.wait(jobs).unwrap();
    }
}
pub fn focus_request(node: &Node) -> (&'static str, Value) {
    match node.kind {
        Kind::Workspace => ("workspace.focus", json!({"workspace_id":node.id})),
        Kind::Tab => ("tab.focus", json!({"tab_id":node.id})),
        Kind::Pane => ("pane.focus", json!({"pane_id":node.id})),
    }
}
#[derive(Default)]
struct ProcessEvidence {
    entry: Option<(String, Instant, Vec<String>)>,
}
impl ProcessEvidence {
    fn names(&mut self, client: &Client, pane: &str) -> Vec<String> {
        if let Some((id, fetched, names)) = &self.entry
            && id == pane
            && fetched.elapsed() < Duration::from_millis(1500)
        {
            return names.clone();
        }
        // Optional read-only evidence: missing/unsupported metadata must not
        // hide a successful pane.read. Ambiguous output stays in scroll mode.
        let names = client
            .call("pane.process_info", json!({"pane_id":pane}))
            .ok()
            .and_then(|v| {
                v["process_info"]["foreground_processes"]
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|process| process["name"].as_str().map(str::to_owned))
                            .collect::<Vec<_>>()
                    })
            })
            .unwrap_or_default();
        self.entry = Some((pane.to_owned(), Instant::now(), names.clone()));
        names
    }
}
fn perform(client: &Client, job: Job, evidence: &mut ProcessEvidence) -> Update {
    match job {
        Job::Snapshot => Update::Snapshot(
            client
                .call("session.snapshot", json!({}))
                .and_then(|v| {
                    Inventory::from_snapshot(
                        v.get("snapshot")
                            .context("Snapshot response is missing snapshot")?,
                    )
                })
                .map_err(|e| format!("{e:#}")),
        ),
        Job::Preview(pane, generation) => {
            let processes = evidence.names(client, &pane);
            let result = client
                .call(
                    "pane.read",
                    json!({"pane_id":pane,"source":"visible","format":"ansi"}),
                )
                .and_then(|v| {
                    Ok(parse_ansi(
                        v["read"]["text"]
                            .as_str()
                            .context("Preview response is missing text")?,
                    ))
                })
                .map_err(|e| format!("{e:#}"));
            let mode = result.as_ref().map_or(PreviewMode::Scroll, |lines| {
                classify_mode(&processes, lines)
            });
            Update::Preview {
                pane,
                generation,
                mode,
                result,
            }
        }
        Job::Focus(node) => {
            let (method, params) = focus_request(&node);
            Update::Focused(
                client
                    .call(method, params)
                    .map(|_| ())
                    .map_err(|e| format!("{e:#}")),
            )
        }
    }
}
struct TerminalGuard;
impl TerminalGuard {
    fn enter() -> Result<Self> {
        enable_raw_mode().context("Cannot enter terminal raw mode")?;
        let guard = Self;
        execute!(
            io::stdout(),
            EnterAlternateScreen,
            EnableBracketedPaste,
            EnableMouseCapture,
            Hide
        )
        .context("Cannot initialize picker terminal")?;
        Ok(guard)
    }
}
impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = execute!(
            io::stdout(),
            Show,
            DisableMouseCapture,
            DisableBracketedPaste,
            LeaveAlternateScreen
        );
        let _ = disable_raw_mode();
    }
}
/// Map a mouse event to a state change and an optional action.
///
/// Hovering inside the tree selects the visible row (selectable and matching
/// only); a left click additionally jumps to it. Scroll events inside the
/// preview scroll the preview; tree wheel falls back to arrow-key navigation.
pub fn mouse_action(
    state: &mut State,
    preview: &mut PreviewView,
    areas: ui::Areas,
    mouse: MouseEvent,
) -> Option<Action> {
    let over_preview = mouse.column >= areas.preview.x
        && mouse.column < areas.preview.right()
        && mouse.row >= areas.preview.y
        && mouse.row < areas.preview.bottom();
    let over_tree = mouse.column >= areas.tree.x
        && mouse.column < areas.tree.right()
        && mouse.row >= areas.tree.y
        && mouse.row < areas.tree.bottom();
    let row_node = |state: &State, mouse: &MouseEvent| {
        state
            .inventory
            .rows
            .get(state.scroll + (mouse.row - areas.tree.y) as usize)
            .filter(|n| state.selectable(n) && state.matches(n))
            .cloned()
    };
    match mouse.kind {
        MouseEventKind::ScrollUp if over_preview => {
            if mouse.modifiers.contains(KeyModifiers::SHIFT) {
                preview.scroll(-4, 0);
            } else {
                preview.scroll(0, 3);
            }
            None
        }
        MouseEventKind::ScrollDown if over_preview => {
            if mouse.modifiers.contains(KeyModifiers::SHIFT) {
                preview.scroll(4, 0);
            } else {
                preview.scroll(0, -3);
            }
            None
        }
        MouseEventKind::ScrollLeft if over_preview => {
            preview.scroll(-4, 0);
            None
        }
        MouseEventKind::ScrollRight if over_preview => {
            preview.scroll(4, 0);
            None
        }
        MouseEventKind::Moved if over_tree => {
            if let Some(node) = row_node(state, &mouse) {
                state.selected = Some(node.id);
            }
            None
        }
        MouseEventKind::Down(MouseButton::Left) if over_tree => {
            let node = row_node(state, &mouse)?;
            state.selected = Some(node.id.clone());
            state.pending.clear();
            Some(Action::Focus(Box::new(node)))
        }
        MouseEventKind::ScrollDown => {
            state.handle(event::KeyCode::Down.into());
            None
        }
        MouseEventKind::ScrollUp => {
            state.handle(event::KeyCode::Up.into());
            None
        }
        _ => None,
    }
}
pub fn run(client: Client, config: Config, preferred: Option<String>) -> Result<()> {
    let mut background = Background::new(client);
    background.watch_focus_loss();
    let _guard = TerminalGuard::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))
        .context("Cannot initialize terminal renderer")?;
    let mut state = State::new(config, Inventory::default(), None);
    let mut preview = PreviewView::default();
    let mut initial = true;
    let mut focusing = false;
    let mut last_snapshot = Instant::now();
    let mut last_preview = Instant::now();
    background.snapshot();
    loop {
        while let Ok(update) = background.events.try_recv() {
            match update {
                Update::Snapshot(Ok(inventory)) => {
                    if initial {
                        state.selected =
                            preferred.clone().or_else(|| inventory.focused_pane.clone());
                        initial = false;
                    }
                    state.update_inventory(inventory);
                    if state.message.starts_with("Session unavailable:") {
                        state.message.clear();
                    }
                }
                Update::Snapshot(Err(error)) => {
                    state.message = format!("Session unavailable: {error}")
                }
                Update::Preview {
                    pane,
                    generation,
                    mode,
                    result,
                } => {
                    if preview.apply(&pane, generation, result) {
                        let agent = state
                            .inventory
                            .node(&pane)
                            .is_some_and(|node| !node.agent.is_empty());
                        preview.set_mode(if agent { PreviewMode::Scroll } else { mode });
                    }
                }
                Update::Focused(Ok(())) => return Ok(()),
                Update::Focused(Err(error)) => {
                    focusing = false;
                    state.message = format!("Jump failed: {error}");
                    background.snapshot();
                }
                Update::FocusLost => return Ok(()),
            }
        }
        if last_snapshot.elapsed() >= Duration::from_millis(1500) {
            background.snapshot();
            last_snapshot = Instant::now();
        }
        let pane = state.selected_node().and_then(|n| n.preview_pane.clone());
        let changed = preview.select(pane);
        if (changed || last_preview.elapsed() >= Duration::from_millis(500)) && !focusing {
            if let Some(pane) = preview.pane_id.clone() {
                background.preview(pane, preview.generation);
            }
            last_preview = Instant::now();
        }
        let mut areas = ui::Areas::default();
        terminal.draw(|frame| areas = ui::render(frame, &mut state, &mut preview))?;
        if !event::poll(Duration::from_millis(40))? {
            continue;
        }
        let action = match event::read()? {
            Event::Key(key) if preview.handle_key(key) => None,
            Event::Key(key) => state.handle(key),
            Event::Paste(text) => {
                state.paste(&text);
                None
            }
            Event::Mouse(mouse) => mouse_action(&mut state, &mut preview, areas, mouse),
            _ => None,
        };
        match action {
            Some(Action::Quit) => return Ok(()),
            Some(Action::Focus(node)) if !focusing => {
                state.message = format!("Jumping to {}...", ui::clean(&node.label));
                background.focus(*node);
                focusing = true;
            }
            _ => {}
        }
    }
}
