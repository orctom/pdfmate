# PDFMate Multi-Tab Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add multi-tab PDF support so users can open multiple documents, switch/close/reorder tabs, and restore the tab session on startup.

**Architecture:** Replace single-document `AppState` with a tab collection on `PdfMateApp` where each tab owns its own `TabState`/`DocView`/worker. Keep MuPDF work on per-tab workers, render only the active tab, and persist open tab order plus active tab path in `AppStateData`.

**Tech Stack:** Rust, egui/eframe 0.27, crossbeam-channel workers, serde JSON state persistence.

**Spec:** `docs/superpowers/specs/2026-11-30-pdfmate-multi-tabs-design.md`

## Global Constraints

- **MuPDF on worker only:** `Document/Page/Pixmap/TextPage` operations stay on worker threads; UI receives plain DTOs.
- **Per-tab isolation:** each open document has its own worker/DocView state; background tabs do not get active-tab render requests.
- **Session restore:** persist open tab order and active tab path; startup restores lazily (active tab loads immediately, others on first activation).
- **Duplicate open:** opening an already-open normalized path activates existing tab, no duplicate tab.
- **Close behavior:** tab close button and `Cmd/Ctrl+W` close target/active tab; closing last tab shows empty state.
- **v1 interactions:** click switch, close, active highlight, drag reorder with persisted order; no split windows, no same-file duplicate tabs, no middle-click close.

## Review Focus

- **Opening same file twice creates duplicate tabs** — same normalized path should activate existing tab; expect path normalization/dedupe.
- **Background tab event lost or applied to wrong tab** — worker events must update the tab that owns that worker/request; expect per-tab polling and identity checks.
- **Closing Opening tab leaks worker/join handle** — close must send `Command::Close` and join worker for Opening/Ready tabs.
- **Startup restore loads all tabs eagerly** — only active restored tab should load immediately; others remain Pending until activated.
- **Drag reorder loses active tab or persistence** — reorder must move tab ids/order only, keep active tab id, and persist `open_tabs/active_tab_path`.

---

## File Structure

- Modify: `src/state/mod.rs` — add `open_tabs` and `active_tab_path` persistence fields and tests.
- Modify: `src/app.rs` — introduce `Tab`/`TabState`, tab-aware app state, open/close/switch/reorder/restore, tab bar UI, per-tab worker polling, active-tab rendering/actions.
- Create: `docs/manual-tabs-acceptance.md` — manual acceptance checklist.
- Test: `src/state/mod.rs`, `src/app.rs`.

## Task 1: Persist Open Tabs Session State

**Files:**
- Modify: `src/state/mod.rs`
- Test: `src/state/mod.rs`

**Interfaces:**
- Produces: `AppStateData { open_tabs: Vec<String>, active_tab_path: Option<String>, ... }` with `#[serde(default)]`.
- Consumes: existing `load_state/save_state` JSON behavior.

- [ ] **Step 1: Write failing tests for open tabs persistence**

Add to `src/state/mod.rs` tests:

```rust
#[test]
fn open_tabs_roundtrip() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.json");
    let state = AppStateData {
        open_tabs: vec!["/tmp/a.pdf".into(), "/tmp/b.pdf".into()],
        active_tab_path: Some("/tmp/b.pdf".into()),
        ..AppStateData::default()
    };
    save_state(&path, &state).unwrap();
    let loaded = load_state(&path);
    assert_eq!(loaded.open_tabs, vec!["/tmp/a.pdf", "/tmp/b.pdf"]);
    assert_eq!(loaded.active_tab_path.as_deref(), Some("/tmp/b.pdf"));
}

#[test]
fn old_state_without_open_tabs_defaults() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.json");
    std::fs::write(
        &path,
        r#"{"version":1,"recent_files":[],"reading_states":{},"theme":"system"}"#,
    )
    .unwrap();
    let loaded = load_state(&path);
    assert!(loaded.open_tabs.is_empty());
    assert_eq!(loaded.active_tab_path, None);
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test open_tabs_roundtrip -- --nocapture`
Expected: FAIL because fields do not exist.

- [ ] **Step 3: Implement fields with defaults**

In `src/state/mod.rs`, update `AppStateData`:

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppStateData {
    pub version: u32,
    pub recent_files: Vec<RecentFile>,
    pub reading_states: HashMap<String, ReadingState>,
    #[serde(default)]
    pub theme: ThemePreference,
    #[serde(default)]
    pub open_tabs: Vec<String>,
    #[serde(default)]
    pub active_tab_path: Option<String>,
}

impl Default for AppStateData {
    fn default() -> Self {
        Self {
            version: 1,
            recent_files: Vec::new(),
            reading_states: HashMap::new(),
            theme: ThemePreference::System,
            open_tabs: Vec::new(),
            active_tab_path: None,
        }
    }
}
```

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test open_tabs_roundtrip old_state_without_open_tabs_defaults -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/state/mod.rs
git commit -m "feat: persist open tab session state"
```

## Task 2: Tab Model Helpers

**Files:**
- Modify: `src/app.rs`
- Test: `src/app.rs`

**Interfaces:**
- Produces: `Tab`, `TabState`, helper functions for dedupe/open/close/reorder/restore decisions.
- Consumes: normalized paths, existing `DocView`.

- [ ] **Step 1: Write failing unit tests for tab helpers**

Add to `src/app.rs` tests module:

```rust
#[test]
fn open_or_activate_dedupes_by_path() {
    let mut tabs = vec![Tab {
        id: 1,
        path: PathBuf::from("/tmp/a.pdf"),
        state: TabState::Pending,
    }];
    let active = Some(1u64);
    let (active, opened_new) =
        open_or_activate_tab(&mut tabs, &mut 2u64, PathBuf::from("/tmp/a.pdf"), active);
    assert_eq!(active, Some(1));
    assert!(!opened_new);
    assert_eq!(tabs.len(), 1);
}

#[test]
fn close_tab_selects_right_then_left() {
    let mut tabs = vec![
        Tab { id: 1, path: PathBuf::from("/a.pdf"), state: TabState::Pending },
        Tab { id: 2, path: PathBuf::from("/b.pdf"), state: TabState::Pending },
        Tab { id: 3, path: PathBuf::from("/c.pdf"), state: TabState::Pending },
    ];
    let mut active = Some(2u64);
    close_tab_by_id(&mut tabs, &mut active, 2);
    assert_eq!(active, Some(3));
    close_tab_by_id(&mut tabs, &mut active, 3);
    assert_eq!(active, Some(1));
}

#[test]
fn reorder_tab_moves_and_keeps_active() {
    let mut tabs = vec![
        Tab { id: 1, path: PathBuf::from("/a.pdf"), state: TabState::Pending },
        Tab { id: 2, path: PathBuf::from("/b.pdf"), state: TabState::Pending },
        Tab { id: 3, path: PathBuf::from("/c.pdf"), state: TabState::Pending },
    ];
    reorder_tab(&mut tabs, 1, 2);
    let ids: Vec<u64> = tabs.iter().map(|t| t.id).collect();
    assert_eq!(ids, vec![2, 3, 1]);
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test open_or_activate_dedupes_by_path -- --nocapture`
Expected: FAIL because Tab/TabState/helpers don't exist.

- [ ] **Step 3: Implement Tab model and helpers**

Add near DocView/AppState in `src/app.rs`:

```rust
struct Tab {
    id: u64,
    path: PathBuf,
    state: TabState,
}

enum TabState {
    Pending,
    Opening { worker: WorkerHandle },
    Ready(Box<DocView>),
    Error { message: String },
}

fn tab_path_key(path: &Path) -> String {
    normalize_path_key(path)
}

fn find_tab_by_path(tabs: &[Tab], path: &Path) -> Option<u64> {
    let key = tab_path_key(path);
    tabs.iter()
        .find(|t| tab_path_key(&t.path) == key)
        .map(|t| t.id)
}

fn open_or_activate_tab(
    tabs: &mut Vec<Tab>,
    next_tab_id: &mut u64,
    path: PathBuf,
    active_tab_id: Option<u64>,
) -> (Option<u64>, bool) {
    if let Some(id) = find_tab_by_path(tabs, &path) {
        return (Some(id), false);
    }
    let id = *next_tab_id;
    *next_tab_id += 1;
    tabs.push(Tab {
        id,
        path,
        state: TabState::Pending,
    });
    (Some(id), true)
}

fn close_tab_by_id(tabs: &mut Vec<Tab>, active_tab_id: &mut Option<u64>, tab_id: u64) {
    let Some(idx) = tabs.iter().position(|t| t.id == tab_id) else {
        return;
    };
    tabs.remove(idx);
    if *active_tab_id == Some(tab_id) {
        *active_tab_id = tabs
            .get(idx)
            .or_else(|| idx.checked_sub(1).and_then(|i| tabs.get(i)))
            .map(|t| t.id);
    }
}

fn reorder_tab(tabs: &mut Vec<Tab>, from: usize, to: usize) {
    if from == to || from >= tabs.len() || to >= tabs.len() {
        return;
    }
    let tab = tabs.remove(from);
    tabs.insert(to, tab);
}
```

Add a helper for restore dedupe:

```rust
fn dedupe_paths(paths: &[String]) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for p in paths {
        let pb = PathBuf::from(p);
        let key = tab_path_key(&pb);
        if seen.insert(key) {
            out.push(pb);
        }
    }
    out
}
```

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test open_or_activate_dedupes_by_path close_tab_selects_right_then_left reorder_tab_moves_and_keeps_active -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/app.rs
git commit -m "feat: add tab model helpers"
```

## Task 3: Refactor App to Tabbed Document State

**Files:**
- Modify: `src/app.rs`
- Test: `src/app.rs` (compile + existing tests)

**Interfaces:**
- Produces: `PdfMateApp { tabs, active_tab_id, next_tab_id, ... }`; no single `AppState` enum.
- Produces: helpers `active_tab`, `active_tab_mut`, `active_doc_mut`, `open_or_activate_path`, `start_loading_tab`, `close_tab`, `save_active_reading_state`, `persist_tabs_state`.
- Consumes: `Tab/TabState` from Task 2, existing `DocView` and worker protocol.

- [ ] **Step 1: Add tabbed fields to PdfMateApp and remove AppState enum**

In `src/app.rs`, replace:

```rust
enum AppState {
    Empty,
    Opening { path: PathBuf, worker: WorkerHandle },
    Ready(Box<DocView>),
    Error { message: String },
}
```

with only `TabState`/`Tab` (Task 2). Change `PdfMateApp` to:

```rust
pub struct PdfMateApp {
    tabs: Vec<Tab>,
    active_tab_id: Option<u64>,
    next_tab_id: u64,
    app_state: AppStateData,
    state_path: Option<PathBuf>,
    status_message: Option<String>,
    print_result_rx: Option<crossbeam_channel::Receiver<Result<(), crate::print::PrintError>>>,
    last_dark_pages_effective: Option<bool>,
}
```

Initialize in `new()`:

```rust
Self {
    tabs: Vec::new(),
    active_tab_id: None,
    next_tab_id: 1,
    app_state,
    state_path,
    status_message: None,
    print_result_rx: None,
    last_dark_pages_effective: None,
}
```

- [ ] **Step 2: Implement tab access and loading helpers**

Add methods to `PdfMateApp`:

```rust
fn active_tab_index(&self) -> Option<usize> {
    self.active_tab_id
        .and_then(|id| self.tabs.iter().position(|t| t.id == id))
}

fn active_tab(&self) -> Option<&Tab> {
    self.active_tab_index().and_then(|i| self.tabs.get(i))
}

fn active_tab_mut(&mut self) -> Option<&mut Tab> {
    self.active_tab_index().and_then(|i| self.tabs.get_mut(i))
}

fn active_doc_mut(&mut self) -> Option<&mut DocView> {
    match self.active_tab_mut().map(|t| &mut t.state) {
        Some(TabState::Ready(view)) => Some(view.as_mut()),
        _ => None,
    }
}

fn persist_tabs_state(&mut self) {
    self.app_state.open_tabs = self
        .tabs
        .iter()
        .map(|t| tab_path_key(&t.path))
        .collect();
    self.app_state.active_tab_path = self
        .active_tab()
        .map(|t| tab_path_key(&t.path));
    self.persist_app_state();
}
```

Add loading:

```rust
fn start_loading_tab(&mut self, tab_id: u64) {
    let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
        return;
    };
    let path = self.tabs[idx].path.clone();
    let worker = spawn_worker();
    if let Err(e) = worker.cmd_tx.send(Command::Open(path.clone())) {
        self.tabs[idx].state = TabState::Error {
            message: format!("failed to send open command: {e}"),
        };
        return;
    }
    self.tabs[idx].state = TabState::Opening { worker };
}
```

- [ ] **Step 3: Refactor open/close/save to tab-aware behavior**

Replace `open_pdf` with:

```rust
fn open_or_activate_path(&mut self, path: PathBuf) {
    self.save_active_reading_state();
    let (active, opened_new) =
        open_or_activate_tab(&mut self.tabs, &mut self.next_tab_id, path.clone(), self.active_tab_id);
    self.active_tab_id = active;
    if opened_new {
        if let Some(id) = active {
            self.start_loading_tab(id);
        }
        let path_key = tab_path_key(&path);
        self.app_state.record_recent(path_key, Self::now_unix_ms());
    } else if let Some(id) = active {
        let is_pending = self
            .tabs
            .iter()
            .find(|t| t.id == id)
            .map(|t| matches!(t.state, TabState::Pending | TabState::Error { .. }))
            .unwrap_or(false);
        if is_pending {
            self.start_loading_tab(id);
        }
    }
    self.persist_tabs_state();
}
```

Update `save_current_reading_state` to save active Ready tab only:

```rust
fn save_active_reading_state(&mut self) {
    let Some(view) = self.active_doc_mut() else { return; };
    let path_key = normalize_path_key(&view.path);
    self.app_state.set_reading_state(
        path_key,
        ReadingState {
            page_index: view.current_page,
            scroll_y: view.last_scroll_y,
            zoom: view.zoom,
        },
    );
    self.persist_app_state();
}
```

Add close by id:

```rust
fn close_tab(&mut self, tab_id: u64) {
    let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
        return;
    };
    if self.active_tab_id == Some(tab_id) {
        self.save_active_reading_state();
    }
    let mut tab = self.tabs.remove(idx);
    match &mut tab.state {
        TabState::Ready(view) => {
            let _ = view.worker.cmd_tx.send(Command::Close);
            if let Some(join) = view.worker.join.take() {
                let _ = join.join();
            }
        }
        TabState::Opening { worker } => {
            let _ = worker.cmd_tx.send(Command::Close);
            if let Some(join) = worker.join.take() {
                let _ = join.join();
            }
        }
        TabState::Pending | TabState::Error { .. } => {}
    }
    if self.active_tab_id == Some(tab_id) {
        self.active_tab_id = self
            .tabs
            .get(idx)
            .or_else(|| idx.checked_sub(1).and_then(|i| self.tabs.get(i)))
            .map(|t| t.id);
        if let Some(id) = self.active_tab_id {
            let pending = self.tabs.iter().any(|t| t.id == id && matches!(t.state, TabState::Pending));
            if pending { self.start_loading_tab(id); }
        }
    }
    self.persist_tabs_state();
}
```

- [ ] **Step 4: Refactor poll_worker to poll all tabs**

Replace `poll_worker` with per-tab polling. Keep the existing event semantics; only change ownership to the tab.

```rust
fn poll_worker(&mut self, ctx: &egui::Context) {
    let mut idx = 0;
    while idx < self.tabs.len() {
        let tab_id = self.tabs[idx].id;
        let path = self.tabs[idx].path.clone();
        let mut state = std::mem::replace(&mut self.tabs[idx].state, TabState::Pending);
        match &mut state {
            TabState::Opening { worker } => {
                // move existing Opening branch logic here, but write into this tab
                // on WorkerEvent::Opened: build DocView as before, take worker, set TabState::Ready
                // on WorkerEvent::Fatal: set TabState::Error
                // on TryRecvError::Empty: keep Opening
                // on Disconnected: set TabState::Error
            }
            TabState::Ready(view) => {
                // move existing Ready branch logic here, operating on this view
                // keep all request_id/current checks and event handling identical
            }
            TabState::Pending | TabState::Error { .. } => {}
        }
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.state = state;
        }
        idx += 1;
    }
}
```

Concrete rules while moving code:
- Preserve existing `is_current` guards and `view.request_id/search_id_counter` checks.
- For Ready events that mutate `view`, keep same field updates as before.
- `WorkerEvent::Fatal` in Ready tab becomes `TabState::Error { message }` for that tab only.
- Do not request visible-page renders for background tabs in `render_doc`; `render_doc` is called only for active tab.

- [ ] **Step 5: Update lifecycle hooks and compile**

- Update `on_exit`: `self.save_active_reading_state(); self.persist_tabs_state();` (and ensure workers are not leaked on normal process exit; OS cleans up, but avoid explicit destructive joins that block unnecessarily unless already safe).
- Replace all `self.state`/`open_pdf`/`close_current_doc`/`save_current_reading_state` call sites with tab-aware equivalents.
- Update central panel empty/opening/error rendering to use active tab state.

Run: `cargo test -- --nocapture`
Expected: PASS.

Run: `cargo fmt --check`
Expected: PASS.

```bash
git add src/app.rs
git commit -m "refactor: switch app to tabbed document state"
```

## Task 4: Tab Bar UI and Tab Actions

**Files:**
- Modify: `src/app.rs`
- Test: `src/app.rs`

**Interfaces:**
- Produces: tab bar rendering when `tabs.len() >= 1`, tab click switch, close button, `Cmd/Ctrl+W`, `File > Close Tab`.
- Consumes: tabbed state from Task 3.

- [ ] **Step 1: Write failing unit test for tab title helper**

Add to `src/app.rs` tests:

```rust
#[test]
fn tab_title_uses_filename() {
    let title = tab_title(&PathBuf::from("/tmp/report.pdf"));
    assert_eq!(title, "report.pdf");
}
```

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test tab_title_uses_filename -- --nocapture`
Expected: FAIL with missing function.

- [ ] **Step 3: Implement tab title helper and tab bar UI**

Add helper:

```rust
fn tab_title(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| path.display().to_string())
}
```

In `update()`, add tab bar panel after menu bar when `!self.tabs.is_empty()`:

```rust
if !self.tabs.is_empty() {
    egui::TopBottomPanel::top("tab_bar").show(ctx, |ui| {
        egui::ScrollArea::horizontal().show(ui, |ui| {
            ui.horizontal(|ui| {
                let mut switch_to: Option<u64> = None;
                let mut close_tab: Option<u64> = None;
                let tabs_snapshot: Vec<(u64, String, String, bool)> = self.tabs.iter().map(|t| {
                    (t.id, tab_title(&t.path), t.path.display().to_string(), self.active_tab_id == Some(t.id))
                }).collect();
                for (id, title, full, active) in tabs_snapshot {
                    let label = if active { format!("{} ", title) } else { title.clone() };
                    let resp = ui.selectable_label(active, label).on_hover_text(full);
                    if resp.clicked() {
                        switch_to = Some(id);
                    }
                    if ui.small_button("×").clicked() {
                        close_tab = Some(id);
                    }
                    ui.separator();
                }
                if let Some(id) = close_tab {
                    self.close_tab(id);
                } else if let Some(id) = switch_to {
                    self.switch_to_tab(id);
                }
            });
        });
    });
}
```

Add `switch_to_tab`:

```rust
fn switch_to_tab(&mut self, tab_id: u64) {
    if self.active_tab_id == Some(tab_id) { return; }
    self.save_active_reading_state();
    self.active_tab_id = Some(tab_id);
    let pending = self.tabs.iter().any(|t| t.id == tab_id && matches!(t.state, TabState::Pending | TabState::Error { .. }));
    if pending { self.start_loading_tab(tab_id); }
    self.persist_tabs_state();
}
```

- [ ] **Step 4: Add Cmd/Ctrl+W and File > Close Tab**

In menu bar `File` menu, add:

```rust
let has_tab = self.active_tab_id.is_some();
if ui.add_enabled(has_tab, egui::Button::new("Close Tab")).clicked() {
    if let Some(id) = self.active_tab_id { self.close_tab(id); }
    ui.close_menu();
}
```

In keyboard handling:

```rust
let cmd_w = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::W));
if cmd_w {
    if let Some(id) = self.active_tab_id { self.close_tab(id); }
}
```

- [ ] **Step 5: Update rendering/actions for active tab**

- Replace `match &mut self.state { ... }` in central panel with active tab rendering:
  - no tabs -> empty message.
  - active Pending/Opening -> loading message.
  - active Error -> error message.
  - active Ready -> `render_doc(ui, view, dark_pages)`.
- Update all action handlers (zoom, search, print, properties, toc, copy, link behavior) to use `active_doc_mut()` / active tab.
- Update `open_clicked`/recent open to call `open_or_activate_path`.

- [ ] **Step 6: Run tests and commit**

Run: `cargo test tab_title_uses_filename -- --nocapture`
Expected: PASS.

Run: `cargo test -- --nocapture`
Expected: PASS.

```bash
git add src/app.rs
git commit -m "feat: add tab bar and tab actions"
```

## Task 5: Drag Reorder and Persisted Tab Order

**Files:**
- Modify: `src/app.rs`
- Test: `src/app.rs`

**Interfaces:**
- Produces: drag reorder in tab bar, persisted `open_tabs/active_tab_path` after reorder.
- Consumes: `reorder_tab` helper and tab bar from Tasks 2/4.

- [ ] **Step 1: Add failing reorder persistence/helper test (if needed)**

Existing `reorder_tab_moves_and_keeps_active` covers model. Add a test for reorder by id:

```rust
#[test]
fn reorder_tab_by_id_updates_order() {
    let mut tabs = vec![
        Tab { id: 1, path: PathBuf::from("/a.pdf"), state: TabState::Pending },
        Tab { id: 2, path: PathBuf::from("/b.pdf"), state: TabState::Pending },
    ];
    reorder_tab_by_id(&mut tabs, 1, 1);
    let ids: Vec<u64> = tabs.iter().map(|t| t.id).collect();
    assert_eq!(ids, vec![2, 1]);
}
```

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test reorder_tab_by_id_updates_order -- --nocapture`
Expected: FAIL missing helper.

- [ ] **Step 3: Implement reorder helper and UI drag state**

Add helper:

```rust
fn reorder_tab_by_id(tabs: &mut Vec<Tab>, drag_id: u64, to_idx: usize) {
    let Some(from_idx) = tabs.iter().position(|t| t.id == drag_id) else { return; };
    if from_idx == to_idx || to_idx >= tabs.len() { return; }
    let tab = tabs.remove(from_idx);
    let to_idx = to_idx.min(tabs.len());
    tabs.insert(to_idx, tab);
}
```

Add drag state in `PdfMateApp`:

```rust
drag_tab_id: Option<u64>,
```

In tab bar, for each tab response record drag start (`response.drag_started()` sets drag_tab_id) and on hover while dragging compute target index; on release call `reorder_tab_by_id` and `persist_tabs_state()`. Keep implementation simple; if precise insertion is complex, use swap-on-hover with clear visual feedback.

- [ ] **Step 4: Run tests**

Run: `cargo test reorder_tab_by_id_updates_order -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/app.rs
git commit -m "feat: support tab drag reorder"
```

## Task 6: Startup Lazy Restore and Persistence Wiring

**Files:**
- Modify: `src/app.rs`
- Test: `src/state/mod.rs`, `src/app.rs`

**Interfaces:**
- Produces: startup restore of saved tabs; lazy load active only; persisted open_tabs/active_tab_path on changes.
- Consumes: `AppStateData.open_tabs/active_tab_path`, tab helpers.

- [ ] **Step 1: Write failing restore helper test**

Add to `src/app.rs` tests:

```rust
#[test]
fn restore_tabs_dedupes_and_selects_active() {
    let paths = vec![
        "/tmp/a.pdf".to_string(),
        "/tmp/a.pdf".to_string(),
        "/tmp/b.pdf".to_string(),
    ];
    let (tabs, active_idx) = restored_tabs(&paths, Some("/tmp/b.pdf"));
    assert_eq!(tabs.len(), 2);
    assert_eq!(active_idx, Some(1));
}
```

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test restore_tabs_dedupes_and_selects_active -- --nocapture`
Expected: FAIL missing helper.

- [ ] **Step 3: Implement restore helper and startup wiring**

Add helper:

```rust
fn restored_tabs(paths: &[String], active_path: Option<&str>) -> (Vec<Tab>, Option<usize>) {
    let mut tabs = Vec::new();
    let mut next_id = 1u64;
    for p in dedupe_paths(paths) {
        tabs.push(Tab { id: next_id, path: p, state: TabState::Pending });
        next_id += 1;
    }
    let active_idx = active_path
        .and_then(|ap| {
            let key = tab_path_key(Path::new(ap));
            tabs.iter().position(|t| tab_path_key(&t.path) == key)
        })
        .or_else(|| if tabs.is_empty() { None } else { Some(tabs.len() - 1) });
    (tabs, active_idx)
}
```

In `PdfMateApp::new`, after loading `app_state`, restore tabs:

```rust
let (mut tabs, active_idx) = restored_tabs(&app_state.open_tabs, app_state.active_tab_path.as_deref());
let active_tab_id = active_idx.and_then(|i| tabs.get(i).map(|t| t.id));
let next_tab_id = tabs.iter().map(|t| t.id).max().unwrap_or(0) + 1;
let mut app = Self { tabs, active_tab_id, next_tab_id, /* ... */ };
if let Some(id) = app.active_tab_id {
    app.start_loading_tab(id);
}
app
```

- [ ] **Step 4: Persist on tab lifecycle events**

Call `persist_tabs_state()` after: open_or_activate_path creates/activates, close_tab, switch_to_tab, reorder drop, restore normalization. Keep reading state saves on switch/close/exit.

- [ ] **Step 5: Run tests and commit**

Run: `cargo test restore_tabs_dedupes_and_selects_active -- --nocapture`
Expected: PASS.

Run: `cargo test -- --nocapture`
Expected: PASS.

```bash
git add src/app.rs src/state/mod.rs
git commit -m "feat: restore and persist tab sessions"
```

## Task 7: Manual Acceptance and Full Verification

**Files:**
- Create: `docs/manual-tabs-acceptance.md`
- Modify: any files needed for fixes found during verification

- [ ] **Step 1: Write manual acceptance checklist**

Create `docs/manual-tabs-acceptance.md`:

```markdown
# Manual Tabs Acceptance

## Setup
- Run: `cargo run`
- Have 2-3 local PDF files available.

## Checklist
- [ ] **Single tab visible:** opening one file shows tab bar with that file.
- [ ] **Multiple tabs:** opening multiple files creates multiple tabs.
- [ ] **Switch:** clicking tabs switches documents.
- [ ] **Close button:** closing tab removes it; closing active selects adjacent tab.
- [ ] **Cmd/Ctrl+W:** closes active tab; last close shows empty state.
- [ ] **Duplicate open:** opening already-open file activates existing tab (no duplicate).
- [ ] **Drag reorder:** tabs can be reordered; order persists after restart.
- [ ] **Session restore:** restart restores tab set, order, and active tab.
- [ ] **Lazy restore:** non-active restored tabs load on first activation.
- [ ] **Per-tab state:** scroll/zoom/search/selection remain per tab when switching.
- [ ] **Error isolation:** missing/bad restored tab shows error without breaking others.
```

- [ ] **Step 2: Run full verification**

Run: `cargo fmt --check`
Expected: PASS.

Run: `cargo test`
Expected: PASS.

Run: `cargo clippy --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 3: Commit**

```bash
git add docs/manual-tabs-acceptance.md
# include any verification fixes
git commit -m "docs: add manual tabs acceptance checklist"
```

If verification fixes were needed, commit them separately with `fix:` messages before this docs commit.

---

## Execution Handoff

After saving and self-reviewing the plan, ask the user to review and choose an execution method before implementation.

**"Plan complete and saved to `docs/superpowers/plans/2026-11-30-pdfmate-multi-tabs.md`. Please review the plan. Which execution approach would you prefer?**

- **Subagent-driven** - A fresh subagent implements each task and a fresh reviewer checks it before the next one starts, then a whole-branch review at the end. Most thorough; costs a fresh context per task and per review.
- **Native** - I implement every task myself in this session, the way this harness runs work, then one fresh reviewer on the most capable model checks the whole branch. Cheapest and fastest; no independent review until the end. Runs well with a mid-tier session model, since the plan carries the design.

**For this plan I recommend Native, because the tasks are highly sequential and the core refactor in Task 3 touches shared app state that benefits from continuous in-session context. Does the plan capture what you want, and which approach should we use?"**

