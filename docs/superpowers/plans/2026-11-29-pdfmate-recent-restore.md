# PdfMate Recent Files & Reading Position Restore Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Persist recent opened PDFs and restore page/scroll/zoom when reopening a file.

**Architecture:** Add a small `state` module that owns serde models, recent-list logic, and JSON load/save with atomic writes in the platform config dir. `PdfMateApp` loads state on startup, saves on open/switch/exit, and applies clamped restore state after a document opens.

**Tech Stack:** Rust, `serde`, `serde_json`, `dirs`, std fs/time, existing eframe/egui app.

**Spec:** `docs/superpowers/specs/2026-11-29-pdfmate-recent-restore-design.md`

## Global Constraints

- **Restore scope:** only `page_index`, `scroll_y`, `zoom`.
- **Recent files:** max 10, deduplicated, most-recent-first.
- **Persistence:** JSON file at `<config_dir>/pdfmate/state.json`, versioned (`version: 1`), atomic write via temp+rename.
- **Tolerance:** corrupt/missing/unwritable state must not crash app; missing recent files handled gracefully.
- **Path key:** canonicalized absolute path when possible; fallback to absolute path.
- **Clamp:** restored `page_index < page_count`, `zoom` within app min/max, `scroll_y >= 0`.

## Review Focus

- **Corrupt state file on startup:** app should log and continue with empty state, not panic or block opening PDFs.
- **Restore timing for scroll_y:** applying scroll before layout/content height is ready can land at wrong position; restore must happen when document layout is available.
- **Save on switch/exit:** opening a new file or closing app must persist old document reading state, otherwise users lose position.
- **Missing/moved recent file:** clicking a stale recent entry should surface non-fatal feedback and remove it from recent list.
- **Path normalization mismatch:** same file opened via different path forms should dedupe reasonably; canonicalize fallback must not crash.

---

## File Structure

```text
Cargo.toml                      # add serde, serde_json, dirs
src/
  main.rs                       # add mod state
  lib.rs                        # add pub mod state
  state/
    mod.rs                      # AppStateData, RecentFile, ReadingState, load/save/recent logic
  app.rs                        # load state, save hooks, restore on open, Recent UI
docs/
  manual-recent-restore-acceptance.md
```

---

### Task 1: State Model and Persistence Module

**Files:**
- Modify: `Cargo.toml`
- Create: `src/state/mod.rs`
- Modify: `src/lib.rs`
- Modify: `src/main.rs`
- Test: `src/state/mod.rs`

**Interfaces:**
- Produces: `AppStateData`, `RecentFile`, `ReadingState`, `load_state(path)`, `save_state(path, &AppStateData)`, `default_state_path()`.

- [ ] **Step 1: Add dependencies**

In `Cargo.toml` add:
```toml
serde = { version = "1", features = ["derive"] }
serde_json = "1"
dirs = "5"
```

- [ ] **Step 2: Write failing tests for roundtrip and corrupt fallback**

Create `src/state/mod.rs` with types and stubbed functions, then tests:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn roundtrip_state_json() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.json");
        let mut state = AppStateData::default();
        state.recent_files.push(RecentFile { path: "/tmp/a.pdf".into(), opened_at_unix_ms: 1 });
        state.reading_states.insert("/tmp/a.pdf".into(), ReadingState { page_index: 2, scroll_y: 10.0, zoom: 1.5 });
        save_state(&path, &state).unwrap();
        let loaded = load_state(&path);
        assert_eq!(loaded.recent_files.len(), 1);
        assert_eq!(loaded.reading_states.get("/tmp/a.pdf").unwrap().page_index, 2);
    }

    #[test]
    fn corrupt_state_returns_default() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.json");
        std::fs::write(&path, "{not json").unwrap();
        let loaded = load_state(&path);
        assert!(loaded.recent_files.is_empty());
        assert!(loaded.reading_states.is_empty());
    }
}
```

- [ ] **Step 3: Run tests to verify they fail**

Run: `cargo test state::`
Expected: FAIL (missing types/functions).

- [ ] **Step 4: Implement minimal persistence**

Implement:
```rust
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppStateData {
    pub version: u32,
    pub recent_files: Vec<RecentFile>,
    pub reading_states: std::collections::HashMap<String, ReadingState>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecentFile { pub path: String, pub opened_at_unix_ms: u64 }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReadingState { pub page_index: usize, pub scroll_y: f32, pub zoom: f32 }
```
`load_state`: return default on missing/corrupt. `save_state`: create parent dir, write to `state.json.tmp`, rename. `default_state_path`: `dirs::config_dir().map(|d| d.join("pdfmate").join("state.json"))`.

- [ ] **Step 5: Run tests and commit**

Run: `cargo test state::`
Expected: PASS.

```bash
git add Cargo.toml Cargo.lock src/state/mod.rs src/lib.rs src/main.rs
git commit -m "feat: add persisted app state model"
```

---

### Task 2: Recent List and Restore Logic

**Files:**
- Modify: `src/state/mod.rs`
- Test: `src/state/mod.rs`

**Interfaces:**
- Produces: `AppStateData::record_recent(path, now_ms)`, `remove_recent(path)`, `clear_recent()`, `set_reading_state(path, state)`, `reading_state(path) -> Option<ReadingState>`, `clamp_reading_state(state, page_count, min_zoom, max_zoom)`.

- [ ] **Step 1: Write failing tests**

```rust
#[test]
fn recent_list_dedupes_and_caps_at_10() {
    let mut state = AppStateData::default();
    for i in 0..12 {
        state.record_recent(format!("/tmp/{i}.pdf"), i as u64);
    }
    state.record_recent("/tmp/5.pdf".into(), 99);
    assert_eq!(state.recent_files.len(), 10);
    assert_eq!(state.recent_files[0].path, "/tmp/5.pdf");
}

#[test]
fn clamp_reading_state_bounds_values() {
    let rs = ReadingState { page_index: 99, scroll_y: -5.0, zoom: 10.0 };
    let clamped = clamp_reading_state(rs, 3, 0.25, 5.0);
    assert_eq!(clamped.page_index, 2);
    assert_eq!(clamped.scroll_y, 0.0);
    assert_eq!(clamped.zoom, 5.0);
}
```

- [ ] **Step 2: Run tests to verify fail**

Run: `cargo test state::`
Expected: FAIL.

- [ ] **Step 3: Implement logic**

Implement dedupe by path, insert front, truncate 10. Clamp zoom/page/scroll. `reading_state` returns cloned value.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test state::`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/state/mod.rs
git commit -m "feat: add recent list and reading state restore logic"
```

---

### Task 3: App Wiring - Save, Restore, Recent UI

**Files:**
- Modify: `src/app.rs`
- Modify: `src/ui/toolbar.rs` (if adding Recent button action)
- Create: `docs/manual-recent-restore-acceptance.md`
- Test: `cargo test`, manual acceptance

**Interfaces:**
- Consumes: `state::AppStateData` load/save/record/clamp.
- Produces: startup load, save on switch/close, restore on open, Recent menu UI.

- [ ] **Step 1: Write failing pure/helper tests where practical**

Add tests for any new pure helper (e.g. path key normalization helper in state module or app helper). If helper is in state, test there.

- [ ] **Step 2: Run tests to verify fail**

Run: `cargo test state::`
Expected: FAIL for new helper.

- [ ] **Step 3: Implement app wiring**

In `PdfMateApp` add fields: `app_state: AppStateData`, `state_path: Option<PathBuf>`, `last_scroll_y: f32`, `pending_restore: Option<ReadingState>`.
- On `new()`: load state from default path.
- On open/switch: capture current doc reading state and save.
- On Opened: record recent; if reading state exists set pending_restore (clamped). Apply zoom immediately; apply scroll_y after first layout when content ready.
- Track scroll offset during render (`view.last_scroll_y`).
- On app exit/close: save current doc state and persist file. Use `eframe::App::on_exit` if available; otherwise save on close path.

Add Recent UI in toolbar: button opens egui menu/popup with recent entries and Clear Recent. Missing file click removes it and shows status message.

- [ ] **Step 4: Add manual acceptance checklist**

Create `docs/manual-recent-restore-acceptance.md` with checklist for recent 10, reopen restore page/scroll/zoom, missing file handling, clear recent, corrupt state tolerance.

- [ ] **Step 5: Run tests and commit**

Run: `cargo test`
Expected: PASS.

```bash
git add src/app.rs src/ui/toolbar.rs src/state/mod.rs docs/manual-recent-restore-acceptance.md
git commit -m "feat: restore recent files and reading position"
```

---

## Self-Review Notes

- **Spec coverage:** JSON config persistence (Task 1), recent max10/dedupe/clear (Task 2,3), restore page/scroll/zoom (Task 2,3), corrupt/missing tolerance (Task 1,3), save points on switch/close/open (Task 3).
- **Placeholder scan:** no TBD/TODO/fill-in-later.
- **Type consistency:** `AppStateData/RecentFile/ReadingState` defined in Task 1 and reused by Tasks 2,3.
- **Review focus mapping:** corrupt state startup -> Task 1; scroll_y restore timing -> Task 3; save on switch/exit -> Task 3; missing/moved recent file -> Task 3; path normalization mismatch -> Task 2/3.

## Execution Handoff

Plan complete and saved to `docs/superpowers/plans/2026-11-29-pdfmate-recent-restore.md`. Please review the plan. Which execution approach would you prefer?

- **Subagent-driven** - A fresh subagent implements each task and a fresh reviewer checks it before the next one starts, then a whole-branch review at the end. Most thorough; costs a fresh context per task and per review.
- **Native** - I implement every task myself in this session, the way this harness runs work, then one fresh reviewer on the most capable model checks the whole branch. Cheapest and fastest; no independent review until the end. Runs well with a mid-tier session model, since the plan carries the design.

For this plan I recommend **Native**, because it is a focused persistence/UI wiring feature with clear pure-logic tests and limited concurrency risk. Does the plan capture what you want, and which approach should we use?
