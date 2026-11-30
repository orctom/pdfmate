# PDFMate Multi-Tab Design

**Date:** 2026-11-30  
**Status:** Approved in brainstorming (sections 1-5), pending written-spec review  
**Scope:** Multi-tab document support in PDFMate

## Goal

Allow users to open multiple PDFs in tabs within one window. A single opened document also shows a tab bar. Tabs support switching, closing, drag reordering, and session restore.

## Agreed Understanding

- **Multi-tab:** Multiple PDFs can be open simultaneously; even one open file shows the tab bar.
- **Session restore:** On exit, save open tab set, order, and active tab. On startup, restore lazily: active tab loads immediately; other tabs load on first activation.
- **Duplicate open:** Opening an already-open path switches to the existing tab; no duplicate tab for same normalized path.
- **Close:** Each tab has a close button; `Cmd/Ctrl+W` closes active tab; closing last tab shows empty state.
- **v1 interactions:** Click switch, close button, active highlight, drag reorder; reorder order persisted. No split windows, no duplicate same-file tabs, no middle-click close.

## Architecture

### Data Model

Replace single-document `AppState` with tab-oriented app state.

```rust
struct Tab {
    id: u64,                 // session-unique stable id
    path: PathBuf,
    state: TabState,
}

enum TabState {
    Pending,                 // restored, not loaded yet
    Opening { worker: WorkerHandle },
    Ready(Box<DocView>),
    Error { message: String },
}

pub struct PdfMateApp {
    tabs: Vec<Tab>,
    active_tab_id: Option<u64>,
    next_tab_id: u64,
    app_state: AppStateData,
    state_path: Option<PathBuf>,
    status_message: Option<String>,
    print_result_rx: Option<Receiver<Result<(), crate::print::PrintError>>>,
    last_dark_pages_effective: Option<bool>,
}
```

- `DocView` keeps existing per-document responsibilities: pages, render cache, search, selection, TOC, links, properties, zoom/scroll.
- Global app state remains on `PdfMateApp`/`AppStateData`: recent files, reading states, theme, status message.

### Persistence

Extend `AppStateData` with backward-compatible defaults:

```rust
pub struct AppStateData {
    pub version: u32,
    pub recent_files: Vec<RecentFile>,
    pub reading_states: HashMap<String, ReadingState>,
    #[serde(default)] pub theme: ThemePreference,
    #[serde(default)] pub open_tabs: Vec<String>,      // normalized/canonical path strings in order
    #[serde(default)] pub active_tab_path: Option<String>,
}
```

- Save `open_tabs` order and `active_tab_path` on open/close/reorder/activate/exit as appropriate.
- Restore on startup creates `Pending` tabs in saved order, deduped by normalized path. Active tab is `active_tab_path` if present, else last tab. Only active tab starts loading.
- `reading_states` remain keyed by path; save active Ready tab reading state on switch, close, and exit.

## Tab Lifecycle

### Open / Activate

- `open_or_activate_path(path)`:
  - Normalize path.
  - If a tab with same normalized path exists: activate it; if `Pending`, start loading.
  - Otherwise create new `Pending` tab at end, activate it, start loading.
- `start_loading_tab(tab_id)`: move `Pending/Error` to `Opening`, spawn worker, send `Command::Open`. Failure becomes `Error`.

### Switch

- Clicking tab saves current active Ready tab reading state, sets `active_tab_id`, and loads target if `Pending`.
- Background Ready tabs keep worker/cache/search/selection state.

### Close

- Close button or `Cmd/Ctrl+W` closes target/active tab.
- Save reading state if Ready; send `Command::Close` and join worker for Opening/Ready.
- Remove tab; if active tab closed, select right neighbor else left neighbor; if none remain, empty state.
- Persist tabs/active after close.

### Restore

- Lazy restore: build Pending tabs from saved `open_tabs`; load only active.
- Missing/unopenable restored file becomes `Error` on load; does not affect other tabs.

## UI and Interactions

### Layout

- Top order: menu bar -> tab bar (when >=1 tab) -> toolbar -> content.
- Single open file still shows tab bar.
- No tabs shows empty state.

### Tab Bar

- Each tab shows filename label, active highlight, close button.
- Tooltip shows full path.
- Clicking tab body switches; clicking close closes without ambiguous switch behavior.
- Horizontal overflow handled by horizontal scroll.

### Reorder

- Drag tabs to reorder. Show simple insertion feedback.
- On drop, update tab order and persist. Active tab id unchanged.
- Implement with egui pointer state; no new dependency.

### Keyboard/Menu

- `Cmd/Ctrl+W` closes active tab.
- `File > Open/Recent` use `open_or_activate_path`.
- Add `File > Close Tab` for discoverability (same behavior as Cmd+W).

## Event Polling and Rendering

- Poll all tabs with workers (`Opening`/`Ready`) so background loads/events complete.
- Only active Ready tab renders document and requests visible-page renders.
- Menu/toolbar/search/selection/properties/print actions target active tab.
- Per-tab state remains independent: zoom, scroll, search, selection, toc, links, properties, cache, inflight.

## Edge Cases

- Same filename different paths: filename label, full-path tooltip; no disambiguation suffix in v1.
- Closing Opening tab joins worker.
- Restored missing file: tab becomes Error on activation/load.
- Print result/status message remain app-global and simple.
- Tab reorder changes only order/persistence.

## Testing

### Automated

- `src/state/mod.rs`: open_tabs/active_tab_path default, roundtrip, old-state-without-fields compatibility.
- App/tab logic unit tests: open_or_activate dedupe/switch, close selects adjacent, reorder preserves active id, restore dedupe/fallback.
- Regression: `cargo test`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`.

### Manual Acceptance

Create `docs/manual-tabs-acceptance.md` covering:

- Single file shows tab bar; multiple files show multiple tabs.
- Click switch, close button, Cmd/Ctrl+W, last close gives empty state.
- Opening already-open file switches to existing tab.
- Drag reorder persists across restart.
- Startup restores tab set/order/active tab; lazy loads non-active tabs.
- Each tab preserves scroll/zoom/search/selection when switching back.
- Failed/missing restored tab shows error without breaking others.

## Out of Scope (v1)

- Split windows or detached tabs.
- Duplicate tabs for same file.
- Middle-click close.
- Tab preview thumbnails.
- Cross-tab drag-and-drop of content.
