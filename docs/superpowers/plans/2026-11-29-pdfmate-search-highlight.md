# PDFMate Search + Highlight Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add in-document text search with incremental background scanning, first-hit jump, and current-page match highlighting to PDFMate.

**Architecture:** Extend the existing single worker-thread MuPDF model with incremental search commands/events. The worker scans one page per idle loop iteration, emits page match DTOs, and honors cancelation by `search_id`. The UI keeps search state, navigates global matches, and paints highlight overlays in screen coordinates over rendered page bitmaps.

**Tech Stack:** Rust, `mupdf-rs 0.4`, `egui`/`eframe`, `crossbeam-channel`, existing worker/cache/app modules.

**Spec:** `docs/superpowers/specs/2026-11-29-pdfmate-search-highlight-design.md`

## Global Constraints

- MuPDF `Document/Page/Pixmap` and search operations run only on the worker thread; UI receives plain DTOs.
- Search executes only on explicit Enter/click action; Enter defaults to Next for unchanged active query with results.
- Background full-document search, first hit jumps immediately, later matches accumulate; new search cancels old search.
- Match cap is **2000**; reaching cap stops scan and reports `truncated=true`.
- UI ignores stale search events where `search_id != current search_id`.
- Empty query clears search state/highlights and does not send search command.
- Coordinate mapping must account for non-zero PDF page bounds origin (`bounds.x0/y0`).
- Out of MVP: case/whole-word toggles, results side panel, cross-document search, OCR.

## Review Focus

- Stale search event after query change is applied — user sees matches from an old query; expect stale `search_id` events to be ignored.
- Search blocks rendering/deadlocks worker — user scrolls while searching large PDF and pages never render; expect command handling to stay responsive by scanning at most one page per idle iteration.
- Non-zero page origin mapping shifts highlights — highlights appear offset on PDFs with non-zero bounds origin; expect rect mapping to subtract `bounds.x0/y0`.
- Current match index drifts during incremental accumulation — Next/Prev jumps to wrong match after more pages arrive; expect global match list to be append-only in page order and current index to remain stable.
- Enter on same query with no results triggers unwanted behavior — expect Enter to start search when no active results exist, and to move Next only when active query matches and results exist.

---

## File Structure

- Modify: `src/task/protocol.rs` — add `SearchRect`, search commands/events, and page bounds in `Opened`.
- Modify: `src/engine/doc.rs` — expose page bounds and text search returning normalized page-space rects.
- Modify: `src/task/worker.rs` — incremental search state, cancelation, per-page scan loop interleaved with command handling.
- Modify: `src/ui/toolbar.rs` — search input/buttons/status fields and actions.
- Modify: `src/app.rs` — search state, event handling, next/prev/current match logic, highlight painting, scroll-to-match.
- Create: `docs/manual-search-acceptance.md` — manual GUI acceptance checklist.
- Test: `src/app.rs` (unit tests for pure helpers/state), `src/task/worker.rs` (worker tests), `src/engine/doc.rs` or integration test if practical.

### Task 1: Search Protocol and Page Bounds

**Files:**
- Modify: `src/task/protocol.rs`
- Modify: `src/engine/doc.rs`
- Modify: `src/task/worker.rs`
- Modify: `src/app.rs`
- Test: `src/task/worker.rs`

**Interfaces:**
- Produces: `SearchRect { x0,y0,x1,y1 }`, `Command::SearchStart { search_id, query }`, `Command::SearchCancel { search_id }`.
- Produces: `WorkerEvent::SearchStarted/SearchPageResult/SearchFinished/SearchCancelled/SearchFailed`.
- Produces: `WorkerEvent::Opened { ..., page_bounds_pt: Vec<(f32,f32,f32,f32)> }`.
- Consumes: existing Open/Render/Close behavior unchanged.

- [ ] **Step 1: Write failing worker test for opened page bounds**

Add to `src/task/worker.rs` tests:

```rust
#[test]
fn worker_opened_includes_page_bounds() {
    let worker = spawn_worker();
    worker
        .cmd_tx
        .send(Command::Open("tests/fixtures/small.pdf".into()))
        .unwrap();
    let mut got_bounds = None;
    for _ in 0..200 {
        if let Ok(ev) = worker.event_rx.recv_timeout(Duration::from_millis(50)) {
            if let WorkerEvent::Opened { page_bounds_pt, .. } = ev {
                got_bounds = Some(page_bounds_pt);
                break;
            }
        }
    }
    let bounds = got_bounds.expect("opened bounds");
    assert_eq!(bounds.len(), 1);
    assert!(bounds[0].2 > bounds[0].0);
    assert!(bounds[0].3 > bounds[0].1);
    let _ = worker.cmd_tx.send(Command::Close);
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test worker_opened_includes_page_bounds -- --nocapture`
Expected: FAIL because `WorkerEvent::Opened` has no `page_bounds_pt` field.

- [ ] **Step 3: Implement protocol and bounds plumbing**

In `src/task/protocol.rs`, add:

```rust
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SearchRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}
```

Extend `Command`:

```rust
SearchStart { search_id: u64, query: String },
SearchCancel { search_id: u64 },
```

Extend `WorkerEvent`:

```rust
Opened {
    page_count: usize,
    page_sizes_pt: Vec<(f32, f32)>,
    page_bounds_pt: Vec<(f32, f32, f32, f32)>,
    failed_pages: Vec<usize>,
    toc: Vec<crate::engine::toc::TocNode>,
},
SearchStarted { search_id: u64, query: String, page_count: usize },
SearchPageResult { search_id: u64, page_index: usize, matches: Vec<SearchRect> },
SearchFinished { search_id: u64, total_matches: usize, truncated: bool },
SearchCancelled { search_id: u64 },
SearchFailed { search_id: u64, message: String },
```

In `src/engine/doc.rs`, add:

```rust
pub fn page_bounds_pt(&self, index: usize) -> Result<(f32, f32, f32, f32), EngineError> {
    if index >= self.page_count {
        return Err(EngineError::PageOutOfRange { page: index, count: self.page_count });
    }
    let page = self.doc.load_page(index as i32).map_err(|e| EngineError::PageLoadFailed {
        page: index, message: e.to_string(),
    })?;
    let bounds = page.bounds().map_err(|e| EngineError::PageLoadFailed {
        page: index, message: e.to_string(),
    })?;
    Ok((bounds.x0, bounds.y0, bounds.x1, bounds.y1))
}
```

In worker Open handler, collect `page_bounds_pt` alongside sizes (use fallback bounds from fallback size: `(0.0,0.0,w,h)` when page fails) and include in `Opened`.

In `src/app.rs`, update `Opened` pattern matches to accept `page_bounds_pt` (store in `DocView` as `page_bounds_pt: Vec<(f32,f32,f32,f32)>` and initialize). Keep existing behavior unchanged.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test worker_opened_includes_page_bounds -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/task/protocol.rs src/engine/doc.rs src/task/worker.rs src/app.rs
git commit -m "feat: add search protocol and page bounds metadata"
```

### Task 2: Engine Text Search Mapping

**Files:**
- Modify: `src/engine/doc.rs`
- Test: `src/engine/doc.rs`

**Interfaces:**
- Produces: `PdfDoc::search_page(&self, index: usize, needle: &str, hit_max: u32) -> Result<Vec<SearchRect>, EngineError>`.
- Consumes: `mupdf::Page::search` (`mupdf-rs 0.4.4` returns `Vec<Quad>` with `ul,ur,ll,lr`).
- Produces: normalized axis-aligned rects in page-space, skipping invalid/empty rects.

- [ ] **Step 1: Write failing unit test for quad normalization helper**

Add in `src/engine/doc.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::quad_to_search_rect;

    #[test]
    fn quad_to_search_rect_normalizes_min_max() {
        let rect = quad_to_search_rect(10.0, 20.0, 30.0, 20.0, 10.0, 40.0, 30.0, 40.0);
        assert_eq!(rect.x0, 10.0);
        assert_eq!(rect.y0, 20.0);
        assert_eq!(rect.x1, 30.0);
        assert_eq!(rect.y1, 40.0);
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test quad_to_search_rect_normalizes_min_max -- --nocapture`
Expected: FAIL with "cannot find function `quad_to_search_rect`".

- [ ] **Step 3: Implement search mapping**

In `src/engine/doc.rs`, add helper and method:

```rust
use crate::task::protocol::SearchRect;

fn quad_to_search_rect(ulx: f32, uly: f32, urx: f32, ury: f32, llx: f32, lly: f32, lrx: f32, lry: f32) -> SearchRect {
    let x0 = ulx.min(urx).min(llx).min(lrx);
    let x1 = ulx.max(urx).max(llx).max(lrx);
    let y0 = uly.min(ury).min(lly).min(lry);
    let y1 = uly.max(ury).max(lly).max(lry);
    SearchRect { x0, y0, x1, y1 }
}

pub fn search_page(&self, index: usize, needle: &str, hit_max: u32) -> Result<Vec<SearchRect>, EngineError> {
    if index >= self.page_count {
        return Err(EngineError::PageOutOfRange { page: index, count: self.page_count });
    }
    if needle.is_empty() || hit_max == 0 {
        return Ok(vec![]);
    }
    let page = self.doc.load_page(index as i32).map_err(|e| EngineError::PageLoadFailed {
        page: index, message: e.to_string(),
    })?;
    let quads = page.search(needle, hit_max).map_err(|e| EngineError::RenderFailed {
        page: index,
        message: format!("search failed: {e}"),
    })?;
    let mut out = Vec::with_capacity(quads.len());
    for q in quads {
        let r = quad_to_search_rect(q.ul.x, q.ul.y, q.ur.x, q.ur.y, q.ll.x, q.ll.y, q.lr.x, q.lr.y);
        if r.x1 > r.x0 && r.y1 > r.y0 {
            out.push(r);
        }
    }
    Ok(out)
}
```

If `mupdf-rs 0.4.4` search API differs, adjust only this mapping; keep `SearchRect`/protocol stable.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test quad_to_search_rect_normalizes_min_max -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/engine/doc.rs
git commit -m "feat: add mupdf page search mapping"
```

### Task 3: Worker Incremental Search State Machine

**Files:**
- Create: `tests/fixtures/search_text.pdf`
- Modify: `src/task/worker.rs`
- Test: `src/task/worker.rs`

**Interfaces:**
- Consumes: `Command::SearchStart/SearchCancel`, `PdfDoc::search_page`.
- Produces: `WorkerEvent::SearchStarted/SearchPageResult/SearchFinished/SearchCancelled/SearchFailed`.
- Produces: responsive loop - scans at most one page per idle iteration; drains commands before scanning.

- [ ] **Step 1: Create a searchable text PDF fixture**

Run:
```bash
python3 - <<'PY'
from pathlib import Path
pdf = b"""%PDF-1.4
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 144] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj
4 0 obj << /Length 44 >> stream
BT /F1 24 Tf 72 72 Td (Hello PDFMate Search) Tj ET
endstream
endobj
5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj
xref
0 6
0000000000 65535 f 
0000000010 00000 n 
0000000062 00000 n 
0000000121 00000 n 
0000000255 00000 n 
0000000349 00000 n 
trailer << /Root 1 0 R /Size 6 >>
startxref
428
%%EOF
"""
Path('tests/fixtures/search_text.pdf').write_bytes(pdf)
print('ok')
PY
```
Expected: prints `ok` and creates `tests/fixtures/search_text.pdf`.

- [ ] **Step 2: Write failing worker search test**

Add to `src/task/worker.rs` tests:

```rust
#[test]
fn worker_search_finds_text_and_finishes() {
    let worker = spawn_worker();
    worker
        .cmd_tx
        .send(Command::Open("tests/fixtures/search_text.pdf".into()))
        .unwrap();
    for _ in 0..200 {
        if let Ok(WorkerEvent::Opened { .. }) = worker.event_rx.recv_timeout(Duration::from_millis(50)) {
            break;
        }
    }
    worker
        .cmd_tx
        .send(Command::SearchStart { search_id: 1, query: "Search".into() })
        .unwrap();
    let mut started = false;
    let mut finished = false;
    let mut total = 0usize;
    for _ in 0..400 {
        if let Ok(ev) = worker.event_rx.recv_timeout(Duration::from_millis(50)) {
            match ev {
                WorkerEvent::SearchStarted { search_id, .. } if search_id == 1 => started = true,
                WorkerEvent::SearchFinished { search_id, total_matches, .. } if search_id == 1 => {
                    finished = true;
                    total = total_matches;
                    break;
                }
                _ => {}
            }
        }
    }
    assert!(started);
    assert!(finished);
    assert!(total >= 1);
    let _ = worker.cmd_tx.send(Command::Close);
}
```

- [ ] **Step 3: Run test to verify it fails**

Run: `cargo test worker_search_finds_text_and_finishes -- --nocapture`
Expected: FAIL because search commands/events are not handled.

- [ ] **Step 4: Implement incremental worker search**

In `src/task/worker.rs`, refactor loop to support idle scanning:

```rust
struct ActiveSearch {
    search_id: u64,
    query: String,
    next_page: usize,
    total_matches: usize,
    truncated: bool,
}

fn worker_loop(cmd_rx: Receiver<Command>, event_tx: Sender<WorkerEvent>) {
    let mut doc: Option<PdfDoc> = None;
    let mut active_search: Option<ActiveSearch> = None;
    loop {
        // Drain available commands first for responsiveness/cancelation.
        while let Ok(cmd) = cmd_rx.try_recv() {
            let control = handle_command(cmd, &mut doc, &event_tx, &mut active_search);
            if matches!(control, LoopControl::Stop) { return; }
        }

        if let Some(search) = active_search.as_mut() {
            let Some(pdf) = doc.as_ref() else {
                let _ = event_tx.send(WorkerEvent::SearchFailed { search_id: search.search_id, message: "no document open".to_string() });
                active_search = None;
                continue;
            };
            let page_count = pdf.page_count();
            if search.next_page >= page_count || search.truncated {
                let _ = event_tx.send(WorkerEvent::SearchFinished {
                    search_id: search.search_id,
                    total_matches: search.total_matches,
                    truncated: search.truncated,
                });
                active_search = None;
                continue;
            }
            let page_index = search.next_page;
            search.next_page += 1;
            let remaining = 2000usize.saturating_sub(search.total_matches);
            let hit_max = remaining.min(u32::MAX as usize) as u32;
            match pdf.search_page(page_index, &search.query, hit_max) {
                Ok(mut matches) => {
                    if search.total_matches + matches.len() > 2000 {
                        matches.truncate(2000 - search.total_matches);
                        search.truncated = true;
                    }
                    search.total_matches += matches.len();
                    if !matches.is_empty() {
                        let _ = event_tx.send(WorkerEvent::SearchPageResult {
                            search_id: search.search_id,
                            page_index,
                            matches,
                        });
                    }
                    if search.truncated || search.next_page >= page_count {
                        let _ = event_tx.send(WorkerEvent::SearchFinished {
                            search_id: search.search_id,
                            total_matches: search.total_matches,
                            truncated: search.truncated,
                        });
                        active_search = None;
                    }
                }
                Err(e) => {
                    log::warn!("search failed on page {}: {e}", page_index);
                    // continue scanning other pages
                }
            }
            continue;
        }

        match cmd_rx.recv_timeout(Duration::from_millis(16)) {
            Ok(cmd) => {
                let control = handle_command(cmd, &mut doc, &event_tx, &mut active_search);
                if matches!(control, LoopControl::Stop) { return; }
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
        }
    }
}
```

Update `handle_command` signature to take `active_search: &mut Option<ActiveSearch>`. Handle:

- `SearchStart { search_id, query }`: if `query.trim().is_empty()`, clear any active search and emit `SearchFinished { search_id, total_matches: 0, truncated: false }`; return Continue. Otherwise clear any active search (no event needed for old one; UI ignores stale ids), set `active_search = Some(ActiveSearch { search_id, query: query.clone(), next_page: 0, total_matches: 0, truncated: false })`, emit `SearchStarted { search_id, query, page_count: doc.page_count() }`. If no doc open, emit `SearchFailed { search_id, message: "no document open".into() }`.
- `SearchCancel { search_id }`: if active search exists and ids match, emit `SearchCancelled { search_id }` and clear; if ids differ, ignore.
- `Open`: clear `active_search`.
- `Close`: clear `active_search`, then existing close behavior.

- [ ] **Step 5: Run tests to verify pass**

Run: `cargo test worker_search_finds_text_and_finishes -- --nocapture`
Expected: PASS.

- [ ] **Step 6: Add responsiveness test (render during search)**

Add to `src/task/worker.rs` tests:

```rust
#[test]
fn worker_render_completes_while_search_running() {
    let worker = spawn_worker();
    worker.cmd_tx.send(Command::Open("tests/fixtures/search_text.pdf".into())).unwrap();
    for _ in 0..200 {
        if let Ok(WorkerEvent::Opened { .. }) = worker.event_rx.recv_timeout(Duration::from_millis(50)) { break; }
    }
    worker.cmd_tx.send(Command::SearchStart { search_id: 1, query: "e".into() }).unwrap();
    worker.cmd_tx.send(Command::Render { key: RenderKey { page_index: 0, scale_bucket: 100 }, request_id: 99, pixels_per_point: 1.0 }).unwrap();
    let mut got_render = false;
    for _ in 0..400 {
        if let Ok(ev) = worker.event_rx.recv_timeout(Duration::from_millis(50)) {
            if let WorkerEvent::PageReady { request_id, .. } = ev {
                if request_id == 99 { got_render = true; break; }
            }
        }
    }
    assert!(got_render);
    let _ = worker.cmd_tx.send(Command::Close);
}
```

Run: `cargo test worker_render_completes_while_search_running -- --nocapture`
Expected: PASS.

- [ ] **Step 7: Commit**

```bash
git add src/task/worker.rs tests/fixtures/search_text.pdf
git commit -m "feat: add incremental worker search scan"
```

### Task 4: App Search State and Toolbar Actions

**Files:**
- Modify: `src/ui/toolbar.rs`
- Modify: `src/app.rs`
- Test: `src/app.rs`

**Interfaces:**
- Produces: toolbar search input/actions and status display.
- Produces: `DocView` search state and pure helpers for stale-event guard and match navigation.
- Consumes: worker search events/commands.

- [ ] **Step 1: Write failing unit tests for search navigation/state helpers**

Add to `src/app.rs` tests module:

```rust
#[test]
fn next_match_wraps_around() {
    assert_eq!(next_match_index(Some(0), 3), Some(1));
    assert_eq!(next_match_index(Some(2), 3), Some(0));
    assert_eq!(next_match_index(None, 3), Some(0));
}

#[test]
fn stale_search_event_is_ignored() {
    assert!(!search_event_is_current(5, 6));
    assert!(search_event_is_current(6, 6));
}

#[test]
fn enter_on_same_query_without_results_starts_search() {
    assert!(should_start_search(Some("abc"), "abc", false));
    assert!(!should_start_search(Some("abc"), "abc", true));
    assert!(should_start_search(Some("abc"), "def", true));
}
```

- [ ] **Step 2: Run tests to verify fail**

Run: `cargo test next_match_wraps_around -- --nocapture`
Expected: FAIL with missing helper functions.

- [ ] **Step 3: Implement toolbar and app search state**

In `src/ui/toolbar.rs`, extend `ToolbarAction`:

```rust
pub search_submit: bool,
pub search_prev: bool,
pub search_next: bool,
```

Change `show_toolbar` signature to:

```rust
pub fn show_toolbar(
    ui: &mut egui::Ui,
    page_info: Option<(usize, usize)>,
    zoom: f32,
    has_failed: bool,
    recent_files: &[String],
    search_input: &mut String,
    search_status: &str,
) -> ToolbarAction
```

Render `TextEdit::singleline().hint_text("Search").desired_width(220.0)` for `search_input`, `Prev`/`Next` buttons, and a status label. Set `action.search_submit = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));` set `search_prev/search_next` on button clicks. Keep existing toolbar behavior.

In `src/app.rs`, add helpers:

```rust
fn next_match_index(current: Option<usize>, len: usize) -> Option<usize> {
    if len == 0 { return None; }
    Some(match current { Some(i) => (i + 1) % len, None => 0 })
}
fn prev_match_index(current: Option<usize>, len: usize) -> Option<usize> {
    if len == 0 { return None; }
    Some(match current { Some(0) | None => len - 1, Some(i) => i - 1 })
}
fn search_event_is_current(event_id: u64, current_id: u64) -> bool { event_id == current_id }
fn should_start_search(active_query: Option<&str>, input: &str, has_results: bool) -> bool {
    if input.trim().is_empty() { return false; }
    match active_query {
        Some(q) if q == input => !has_results,
        _ => true,
    }
}
```

Add search fields to `DocView`: `search_input`, `active_query`, `search_id_counter`, `search_status`, `search_total`, `search_truncated`, `matches_by_page: HashMap<usize, Vec<crate::task::protocol::SearchRect>>`, `global_matches: Vec<(usize, usize)>`, `current_match: Option<usize>`, `search_error: Option<String>`.

Handle toolbar actions in `update`:
- if search input changed, update `view.search_input`.
- on submit/next: if query empty -> clear search; else if active_query same and has results -> advance next; else start new search.
- on prev: move prev if results exist.
- starting new search: increment `search_id_counter`, clear matches/count/current/status=Running, send `Command::SearchStart`.

Handle worker events in Ready poll:
- `SearchStarted`: if current, set status Running.
- `SearchPageResult`: if current, append matches in order, update total, if current_match None set first and scroll.
- `SearchFinished`: if current, set Done/truncated.
- `SearchCancelled`: if current, set Cancelled.
- `SearchFailed`: if current, set Failed.

On doc switch/close, best-effort `SearchCancel` not required; clearing state is enough because worker clears on Open/Close.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test next_match_wraps_around stale_search_event_is_ignored -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/ui/toolbar.rs src/app.rs
git commit -m "feat: add search toolbar state and navigation"
```

### Task 5: Highlight Overlay and Match Scrolling

**Files:**
- Modify: `src/app.rs`
- Create: `docs/manual-search-acceptance.md`
- Test: `src/app.rs`

**Interfaces:**
- Consumes: `DocView.page_bounds_pt`, `matches_by_page`, `global_matches/current_match`.
- Produces: on-screen highlight rects and scroll-to-current-match behavior.

- [ ] **Step 1: Write failing unit test for coordinate mapping**

Add to `src/app.rs` tests:

```rust
#[test]
fn maps_search_rect_with_nonzero_bounds_origin() {
    let rect = crate::task::protocol::SearchRect { x0: 110.0, y0: 20.0, x1: 130.0, y1: 40.0 };
    let bounds = (100.0, 10.0, 200.0, 110.0);
    let page_rect = egui::Rect::from_min_size(egui::pos2(50.0, 80.0), egui::vec2(200.0, 200.0));
    let mapped = map_search_rect_to_screen(rect, bounds, page_rect, 2.0);
    assert_eq!(mapped.min.x, 70.0);
    assert_eq!(mapped.min.y, 100.0);
    assert_eq!(mapped.max.x, 110.0);
    assert_eq!(mapped.max.y, 140.0);
}
```

- [ ] **Step 2: Run test to verify fail**

Run: `cargo test maps_search_rect_with_nonzero_bounds_origin -- --nocapture`
Expected: FAIL with missing `map_search_rect_to_screen`.

- [ ] **Step 3: Implement mapping and highlight painting**

Add helper in `src/app.rs`:

```rust
fn map_search_rect_to_screen(
    r: crate::task::protocol::SearchRect,
    bounds: (f32, f32, f32, f32),
    page_rect: egui::Rect,
    zoom: f32,
) -> egui::Rect {
    let (bx0, by0, _, _) = bounds;
    let x0 = page_rect.left() + (r.x0 - bx0) * zoom;
    let y0 = page_rect.top() + (r.y0 - by0) * zoom;
    let x1 = page_rect.left() + (r.x1 - bx0) * zoom;
    let y1 = page_rect.top() + (r.y1 - by0) * zoom;
    egui::Rect::from_min_max(egui::pos2(x0.min(x1), y0.min(y1)), egui::pos2(x0.max(x1), y0.max(y1)))
}
```

In `render_doc`, after page bitmap is drawn, if search matches exist for page:
- get page bounds from `view.page_bounds_pt[page_index]`.
- determine current match for this page if `current_match` points into `global_matches` with same page.
- for each match rect, map to screen and paint fill. Normal: `Color32::from_rgba_unmultiplied(255, 230, 0, 60)`. Current: `Color32::from_rgba_unmultiplied(255, 140, 0, 110)`.
- optionally stroke current match with thin border.

For first hit / current match navigation, when setting current match compute absolute scroll y at current zoom:
`page_top = page_tops_pt[page_index] * zoom + page_index as f32 * PAGE_GAP_PT * zoom` equivalent using the same layout as `render_doc` (use `page_y_offsets` on scaled heights/gap), then `target_y = page_top + (match.y0 - bounds.y0) * zoom - 24.0`. Set `view.pending_scroll_y = Some(target_y.max(0.0))` and `view.scroll_to_page = None`. Reuse existing `pending_scroll_y` handling in `render_doc`.

Create `docs/manual-search-acceptance.md` with checklist covering: Enter search, Next/Prev, Enter same query next, first hit jump, current page all highlights, current match emphasis, zoom alignment, cancel/new query, doc switch clears, 2000 truncation, no match, scanned PDF no crash.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test maps_search_rect_with_nonzero_bounds_origin -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/app.rs docs/manual-search-acceptance.md
git commit -m "feat: highlight search matches on current page"
```

### Task 6: Full Verification and Final Review

**Files:**
- Modify: any files needed for fixes found during verification
- Test: full workspace

**Interfaces:**
- Consumes: all previous tasks.
- Produces: passing tests, clean build, manual acceptance checklist.

- [ ] **Step 1: Run focused search tests**

Run: `cargo test search -- --nocapture`
Expected: PASS for search-related unit/worker tests.

- [ ] **Step 2: Run full test suite**

Run: `cargo test`
Expected: PASS, 0 failed.

- [ ] **Step 3: Run fmt and clippy if available**

Run: `cargo fmt --check`
Expected: PASS or no unexpected formatting drift; if drift from our changes, run `cargo fmt` and include.

Run: `cargo clippy --all-targets -- -D warnings`
Expected: PASS. If existing unrelated warnings block, report them clearly; do not hide failures.

- [ ] **Step 4: Manual smoke**

Run app: `cargo run`
Verify with `docs/manual-search-acceptance.md`.

- [ ] **Step 5: Commit verification/fixes if any**

```bash
git add -A
git commit -m "chore: verify search and highlight"
```

Only create this commit if there are actual verification fixes/docs updates to include.
