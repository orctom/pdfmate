# PDFMate Text Selection and Copy Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add cross-page text selection, word/line selection, and plain-text copy to PDFMate.

**Architecture:** Worker extracts page text into plain DTOs on demand via `GetPageText`; UI caches page text DTOs, performs local hit testing/selection state management, draws selection overlays, and copies text via egui clipboard. MuPDF TextPage objects never leave the worker.

**Tech Stack:** Rust, `mupdf-rs 0.4.4` (`TextPage`/blocks/lines/chars), `egui`/`eframe`, `crossbeam-channel`, existing worker/app modules.

**Spec:** `docs/superpowers/specs/2026-11-30-pdfmate-text-selection-design.md`

## Global Constraints

- MuPDF `Document/Page/TextPage` operations run only on the worker thread; UI receives plain DTOs.
- Text extraction is on-demand; no full-document eager extraction on open.
- Selection supports drag character-level, double-click word, triple-click line, and cross-page continuous selection.
- Default text selection mode: left-drag selects text; wheel/scrollbar/touchpad scroll.
- Copy via `Ctrl/Cmd+C` and right-click `Copy` menu; plain text only.
- Text cache cap 32 pages (LRU), evict least-recently-used pages not intersecting active selection when possible.
- Stale `PageTextReady/Failed` events (mismatched request id / stale doc state) are ignored.
- Coordinate mapping must account for non-zero PDF page bounds origin (`bounds.x0/y0`).

## Review Focus

- Cross-page selection range ordering is wrong when anchor is below focus — copied/highlighted text is reversed or missing; expect lexical min/max by `(page, block, line, char)`.
- Text DTO coordinates ignore page bounds origin — selection highlight is offset on non-zero-origin pages; expect mapping to subtract `bounds.x0/y0`.
- Stale PageTextReady after doc switch populates wrong cache — selection/highlight uses old document text; expect request_id/doc generation guard.
- Double-click word boundary selects too much/too little on punctuation — copied word includes spaces or misses expected chars; expect deterministic whitespace/punctuation boundary rule with tests.
- Clipboard copy fires with no selection or copies stale range — expect copy only when selection has valid range and text is assembled from current cache.

---

## File Structure

- Modify: `src/task/protocol.rs` — add `TextChar/TextLine/TextBlock/PageText`, `GetPageText`, `PageTextReady/PageTextFailed`.
- Modify: `src/engine/doc.rs` — add `extract_page_text(page_index) -> Result<PageText, EngineError>`.
- Modify: `src/task/worker.rs` — handle `GetPageText` command.
- Modify: `src/app.rs` — text cache, selection state, hit testing, pointer interactions, highlight drawing, copy/context menu.
- Create: `docs/manual-text-selection-acceptance.md` — manual GUI acceptance checklist.
- Test: `src/engine/doc.rs`, `src/task/worker.rs`, `src/app.rs`.

### Task 1: Text DTOs and Worker Extraction Command

**Files:**
- Modify: `src/task/protocol.rs`
- Modify: `src/engine/doc.rs`
- Modify: `src/task/worker.rs`
- Test: `src/task/worker.rs`

**Interfaces:**
- Produces: `TextChar`, `TextLine`, `TextBlock`, `PageText` DTOs.
- Produces: `Command::GetPageText { page_index, request_id }`.
- Produces: `WorkerEvent::PageTextReady { request_id, text }`, `WorkerEvent::PageTextFailed { request_id, page_index, message }`.
- Consumes: existing worker command loop.

- [ ] **Step 1: Write failing worker test for GetPageText**

Add to `src/task/worker.rs` tests:

```rust
#[test]
fn worker_get_page_text_returns_text() {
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
        .send(Command::GetPageText { page_index: 0, request_id: 7 })
        .unwrap();
    let mut got = None;
    for _ in 0..200 {
        if let Ok(ev) = worker.event_rx.recv_timeout(Duration::from_millis(50)) {
            if let WorkerEvent::PageTextReady { request_id, text } = ev {
                if request_id == 7 {
                    got = Some(text);
                    break;
                }
            }
        }
    }
    let text = got.expect("page text");
    assert_eq!(text.page_index, 0);
    assert!(!text.blocks.is_empty());
    let all: String = text
        .blocks
        .iter()
        .flat_map(|b| b.lines.iter())
        .flat_map(|l| l.chars.iter())
        .map(|c| c.ch.as_str())
        .collect();
    assert!(all.contains("Search"));
    let _ = worker.cmd_tx.send(Command::Close);
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test worker_get_page_text_returns_text -- --nocapture`
Expected: FAIL because `GetPageText`/text DTOs do not exist.

- [ ] **Step 3: Implement DTOs, command/event, and worker handling**

In `src/task/protocol.rs`, add:

```rust
#[derive(Debug, Clone)]
pub struct TextChar {
    pub bbox: (f32, f32, f32, f32),
    pub ch: String,
}

#[derive(Debug, Clone)]
pub struct TextLine {
    pub bbox: (f32, f32, f32, f32),
    pub chars: Vec<TextChar>,
}

#[derive(Debug, Clone)]
pub struct TextBlock {
    pub bbox: (f32, f32, f32, f32),
    pub lines: Vec<TextLine>,
}

#[derive(Debug, Clone)]
pub struct PageText {
    pub page_index: usize,
    pub bounds_pt: (f32, f32, f32, f32),
    pub blocks: Vec<TextBlock>,
}
```

Add to `Command`:

```rust
GetPageText { page_index: usize, request_id: u64 },
```

Add to `WorkerEvent`:

```rust
PageTextReady { request_id: u64, text: PageText },
PageTextFailed { request_id: u64, page_index: usize, message: String },
```

In `src/engine/doc.rs`, add extraction method:

```rust
pub fn extract_page_text(&self, index: usize) -> Result<crate::task::protocol::PageText, EngineError> {
    if index >= self.page_count {
        return Err(EngineError::PageOutOfRange { page: index, count: self.page_count });
    }
    let page = self.doc.load_page(index as i32).map_err(|e| EngineError::PageLoadFailed {
        page: index, message: e.to_string(),
    })?;
    let bounds = page.bounds().map_err(|e| EngineError::PageLoadFailed {
        page: index, message: e.to_string(),
    })?;
    let bounds_pt = (bounds.x0, bounds.y0, bounds.x1, bounds.y1);
    let text_page = page
        .to_text_page(mupdf::TextPageOptions::PRESERVE_LIGATURES)
        .map_err(|e| EngineError::RenderFailed {
            page: index,
            message: format!("text page failed: {e}"),
        })?;
    let mut blocks = Vec::new();
    for block in text_page.blocks() {
        if block.r#type() != mupdf::TextBlockType::Text {
            continue;
        }
        let mut lines = Vec::new();
        for line in block.lines() {
            let mut chars = Vec::new();
            for ch in line.chars() {
                let Some(c) = ch.char() else { continue; };
                let q = ch.quad();
                let bbox = normalize_quad(q.ul.x, q.ul.y, q.ur.x, q.ur.y, q.ll.x, q.ll.y, q.lr.x, q.lr.y);
                chars.push(crate::task::protocol::TextChar { bbox, ch: c.to_string() });
            }
            if chars.is_empty() { continue; }
            let lb = line.bounds();
            lines.push(crate::task::protocol::TextLine {
                bbox: (lb.x0, lb.y0, lb.x1, lb.y1),
                chars,
            });
        }
        if lines.is_empty() { continue; }
        let bb = block.bounds();
        blocks.push(crate::task::protocol::TextBlock {
            bbox: (bb.x0, bb.y0, bb.x1, bb.y1),
            lines,
        });
    }
    Ok(crate::task::protocol::PageText { page_index: index, bounds_pt, blocks })
}
```

Add helper in `src/engine/doc.rs`:

```rust
fn normalize_quad(ulx: f32, uly: f32, urx: f32, ury: f32, llx: f32, lly: f32, lrx: f32, lry: f32) -> (f32, f32, f32, f32) {
    let x0 = ulx.min(urx).min(llx).min(lrx);
    let x1 = ulx.max(urx).max(llx).max(lrx);
    let y0 = uly.min(ury).min(lly).min(lry);
    let y1 = uly.max(ury).max(lly).max(lry);
    (x0, y0, x1, y1)
}
```

In `src/task/worker.rs` `handle_command`, add:

```rust
Command::GetPageText { page_index, request_id } => {
    let Some(doc) = doc.as_ref() else {
        let _ = event_tx.send(WorkerEvent::PageTextFailed {
            request_id,
            page_index,
            message: "no document open".to_string(),
        });
        return LoopControl::Continue;
    };
    match doc.extract_page_text(page_index) {
        Ok(text) => {
            let _ = event_tx.send(WorkerEvent::PageTextReady { request_id, text });
        }
        Err(e) => {
            let _ = event_tx.send(WorkerEvent::PageTextFailed {
                request_id,
                page_index,
                message: e.to_string(),
            });
        }
    }
    LoopControl::Continue
}
```

In `src/app.rs`, update worker event match arms to ignore `PageTextReady/PageTextFailed` for now (catch-all already handles, but be explicit if catch-all removed later; keep compile-safe).

- [ ] **Step 4: Run test to verify pass**

Run: `cargo test worker_get_page_text_returns_text -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/task/protocol.rs src/engine/doc.rs src/task/worker.rs src/app.rs
git commit -m "feat: add page text extraction DTOs"
```

### Task 2: Selection Data Model and Text Assembly Helpers

**Files:**
- Modify: `src/app.rs`
- Test: `src/app.rs`

**Interfaces:**
- Produces: `TextPos`, `SelectionState`, selection range helpers, text assembly helper.
- Produces: `fn selection_text(page_texts: &HashMap<usize, PageText>, anchor: TextPos, focus: TextPos) -> String`
- Consumes: `PageText` DTO.

- [ ] **Step 1: Write failing unit tests for range and text assembly**

Add to `src/app.rs` tests:

```rust
#[test]
fn selection_range_orders_across_pages() {
    let a = TextPos { page: 2, block: 0, line: 0, char: 1 };
    let b = TextPos { page: 1, block: 3, line: 2, char: 0 };
    let (start, end) = ordered_text_pos(a.clone(), b.clone());
    assert_eq!(start, b);
    assert_eq!(end, a);
}

#[test]
fn selection_text_joins_lines_with_newline() {
    let mut pages = HashMap::new();
    pages.insert(0, PageText {
        page_index: 0,
        bounds_pt: (0.0,0.0,100.0,100.0),
        blocks: vec![TextBlock {
            bbox: (0.0,0.0,100.0,100.0),
            lines: vec![
                TextLine { bbox: (0.0,0.0,100.0,20.0), chars: vec![TextChar{bbox:(0.0,0.0,10.0,10.0), ch:"H".into()}, TextChar{bbox:(10.0,0.0,20.0,10.0), ch:"i".into()}] },
                TextLine { bbox: (0.0,20.0,100.0,40.0), chars: vec![TextChar{bbox:(0.0,20.0,10.0,30.0), ch:"!".into()}] },
            ],
        }],
    });
    let start = TextPos { page:0, block:0, line:0, char:0 };
    let end = TextPos { page:0, block:0, line:1, char:1 };
    assert_eq!(selection_text(&pages, start, end), "Hi\n!");
}
```

- [ ] **Step 2: Run test to verify fail**

Run: `cargo test selection_range_orders_across_pages -- --nocapture`
Expected: FAIL with missing `TextPos`/helpers.

- [ ] **Step 3: Implement selection model helpers**

In `src/app.rs`, add:

```rust
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct TextPos {
    page: usize,
    block: usize,
    line: usize,
    char: usize,
}

#[derive(Debug, Clone)]
struct SelectionState {
    anchor: TextPos,
    focus: TextPos,
    selecting: bool,
}

fn ordered_text_pos(a: TextPos, b: TextPos) -> (TextPos, TextPos) {
    if a <= b { (a, b) } else { (b, a) }
}

fn selection_text(
    pages: &HashMap<usize, crate::task::protocol::PageText>,
    anchor: TextPos,
    focus: TextPos,
) -> String {
    let (start, end) = ordered_text_pos(anchor, focus);
    let mut out = String::new();
    let mut page_indices: Vec<usize> = pages.keys().copied().collect();
    page_indices.sort_unstable();
    for page_index in page_indices {
        if page_index < start.page || page_index > end.page { continue; }
        let Some(page) = pages.get(&page_index) else { continue; };
        for (bi, block) in page.blocks.iter().enumerate() {
            for (li, line) in block.lines.iter().enumerate() {
                let line_start = TextPos { page: page_index, block: bi, line: li, char: 0 };
                let line_end = TextPos { page: page_index, block: bi, line: li, char: line.chars.len() };
                if line_end <= start || line_start > end { continue; }
                let s = if page_index == start.page && bi == start.block && li == start.line { start.char.min(line.chars.len()) } else { 0 };
                let e = if page_index == end.page && bi == end.block && li == end.line { end.char.min(line.chars.len()) } else { line.chars.len() };
                if s < e {
                    if !out.is_empty() && !out.ends_with('\n') { out.push('\n'); }
                    for ch in &line.chars[s..e] { out.push_str(&ch.ch); }
                }
            }
        }
    }
    out
}
```

Add `use crate::task::protocol::{PageText, TextBlock, TextChar, TextLine};` or fully-qualified paths as needed.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test selection_range_orders_across_pages selection_text_joins_lines_with_newline -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/app.rs
git commit -m "feat: add selection range and text assembly helpers"
```

### Task 3: Hit Testing and Word/Line Selection

**Files:**
- Modify: `src/app.rs`
- Test: `src/app.rs`

**Interfaces:**
- Produces: `hit_test_page_text`, `select_word_at`, `select_line_at` helpers.
- Consumes: `PageText` DTO and screen/page mapping.

- [ ] **Step 1: Write failing tests for word and line selection**

Add to `src/app.rs` tests:

```rust
fn sample_page_text() -> PageText {
    PageText {
        page_index: 0,
        bounds_pt: (0.0,0.0,200.0,100.0),
        blocks: vec![TextBlock { bbox:(0.0,0.0,200.0,20.0), lines: vec![TextLine { bbox:(0.0,0.0,200.0,20.0), chars: vec![
            TextChar{bbox:(0.0,0.0,10.0,10.0), ch:"H".into()},
            TextChar{bbox:(10.0,0.0,20.0,10.0), ch:"i".into()},
            TextChar{bbox:(20.0,0.0,30.0,10.0), ch:" ".into()},
            TextChar{bbox:(30.0,0.0,40.0,10.0), ch:"!".into()},
        ]}] }]
    }
}

#[test]
fn double_click_selects_word() {
    let page = sample_page_text();
    let (start, end) = select_word_at(&page, TextPos { page:0, block:0, line:0, char:1 }).unwrap();
    assert_eq!(start.char, 0);
    assert_eq!(end.char, 2);
}

#[test]
fn triple_click_selects_line() {
    let page = sample_page_text();
    let (start, end) = select_line_at(&page, TextPos { page:0, block:0, line:0, char:3 }).unwrap();
    assert_eq!(start.char, 0);
    assert_eq!(end.char, 4);
}
```

- [ ] **Step 2: Run test to verify fail**

Run: `cargo test double_click_selects_word -- --nocapture`
Expected: FAIL missing helpers.

- [ ] **Step 3: Implement hit testing and word/line helpers**

Add helpers in `src/app.rs`:

```rust
fn is_word_char(ch: &str) -> bool {
    ch.chars().all(|c| c.is_alphanumeric() || c == '_')
}

fn select_word_at(page: &PageText, pos: TextPos) -> Option<(TextPos, TextPos)> {
    let line = page.blocks.get(pos.block)?.lines.get(pos.line)?;
    if line.chars.is_empty() { return None; }
    let idx = pos.char.min(line.chars.len().saturating_sub(1));
    if !is_word_char(&line.chars[idx].ch) {
        return Some((TextPos { char: idx, ..pos.clone() }, TextPos { char: idx + 1, ..pos }));
    }
    let mut start = idx;
    let mut end = idx + 1;
    while start > 0 && is_word_char(&line.chars[start - 1].ch) { start -= 1; }
    while end < line.chars.len() && is_word_char(&line.chars[end].ch) { end += 1; }
    Some((TextPos { char: start, ..pos.clone() }, TextPos { char: end, ..pos }))
}

fn select_line_at(page: &PageText, pos: TextPos) -> Option<(TextPos, TextPos)> {
    let line = page.blocks.get(pos.block)?.lines.get(pos.line)?;
    Some((TextPos { char: 0, ..pos.clone() }, TextPos { char: line.chars.len(), ..pos }))
}
```

Add hit-testing helper:

```rust
fn hit_test_page_text(page: &PageText, page_x: f32, page_y: f32) -> Option<TextPos> {
    let mut best: Option<(f32, TextPos)> = None;
    for (bi, block) in page.blocks.iter().enumerate() {
        for (li, line) in block.lines.iter().enumerate() {
            for (ci, ch) in line.chars.iter().enumerate() {
                let (x0,y0,x1,y1) = ch.bbox;
                let inside = page_x >= x0 && page_x <= x1 && page_y >= y0 && page_y <= y1;
                let cx = (x0 + x1) * 0.5;
                let cy = (y0 + y1) * 0.5;
                let dx = page_x - cx;
                let dy = page_y - cy;
                let dist = dx * dx + dy * dy;
                let pos = TextPos { page: page.page_index, block: bi, line: li, char: ci };
                if inside { return Some(pos); }
                if best.as_ref().map(|(d, _)| dist < *d).unwrap_or(true) {
                    best = Some((dist, pos));
                }
            }
        }
    }
    best.map(|(_, p)| p)
}
```

This nearest-char fallback is simple; if needed later, restrict by distance threshold. MVP keeps it predictable.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test double_click_selects_word triple_click_selects_line -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/app.rs
git commit -m "feat: add text hit testing and word line selection"
```

### Task 4: UI Selection Interaction and Text Cache

**Files:**
- Modify: `src/app.rs`
- Test: `src/app.rs`

**Interfaces:**
- Produces: `DocView` text cache/inflight/request_id/selection fields.
- Produces: pointer interaction handling for click/drag/double/triple click and text requests.
- Consumes: `Command::GetPageText`, `WorkerEvent::PageTextReady/PageTextFailed`.

- [ ] **Step 1: Write failing unit test for cache cap helper**

Add to `src/app.rs` tests:

```rust
#[test]
fn text_cache_evicts_oldest_non_selected_page() {
    let mut cache = HashMap::new();
    for i in 0..33usize {
        cache.insert(i, sample_page_text_with_page(i));
    }
    let selected = std::collections::HashSet::from([31usize]);
    evict_text_cache(&mut cache, &selected, 32);
    assert_eq!(cache.len(), 32);
    assert!(cache.contains_key(&31));
}
```

Add helper `sample_page_text_with_page(i)` in tests returning a simple `PageText` with `page_index=i`.

- [ ] **Step 2: Run test to verify fail**

Run: `cargo test text_cache_evicts_oldest_non_selected_page -- --nocapture`
Expected: FAIL missing helper.

- [ ] **Step 3: Implement text cache, event handling, and pointer interactions**

Add fields to `DocView`:

```rust
text_cache: HashMap<usize, PageText>,
text_inflight: HashSet<usize>,
text_request_id: u64,
selection: Option<SelectionState>,
last_click: Option<(egui::Pos2, Instant, u32)>,
```

Initialize them in Opened and clear on doc switch/close.

Add helpers:

```rust
fn evict_text_cache(cache: &mut HashMap<usize, PageText>, selected_pages: &HashSet<usize>, cap: usize) {
    if cache.len() <= cap { return; }
    let mut keys: Vec<usize> = cache.keys().copied().collect();
    keys.sort_unstable();
    for k in keys {
        if cache.len() <= cap { break; }
        if selected_pages.contains(&k) { continue; }
        cache.remove(&k);
    }
}

fn update_click_count(last: &mut Option<(egui::Pos2, Instant, u32)>, pos: egui::Pos2, now: Instant) -> u32 {
    let count = match last {
        Some((last_pos, last_time, last_count))
            if now.duration_since(*last_time) <= Duration::from_millis(500)
                && last_pos.distance(pos) <= 5.0 =>
        {
            (*last_count % 3) + 1
        }
        _ => 1,
    };
    *last = Some((pos, now, count));
    count
}
```

Handle worker events in Ready poll:

```rust
WorkerEvent::PageTextReady { request_id, text } => {
    if request_id == view.text_request_id {
        view.text_inflight.remove(&text.page_index);
        view.text_cache.insert(text.page_index, text);
    }
}
WorkerEvent::PageTextFailed { request_id, page_index, message } => {
    if request_id == view.text_request_id {
        view.text_inflight.remove(&page_index);
        log::warn!("page text failed: {page_index}: {message}");
    }
}
```

Add `request_page_text_if_needed(view, page_index)` which sends `Command::GetPageText` when not cached/inflight.

In `render_doc`/central panel interaction, when pointer is over a page rect:
- on primary down: determine click count (track last click time/pos/count, 500ms/5px threshold).
- single: hit test char -> start selection.
- double: select word.
- triple: select line.
- on drag with selecting: update focus across pages.
- on release: end selecting.
- click empty space: clear selection.

Use `ui.ctx().input(|i| i.pointer.press_origin(), i.pointer.primary_down(), i.pointer.primary_released())` and `response.interact(...)` as needed. Keep logic simple and deterministic.

- [ ] **Step 4: Run test to verify pass**

Run: `cargo test text_cache_evicts_oldest_non_selected_page -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/app.rs
git commit -m "feat: add text cache and selection interactions"
```

### Task 5: Selection Highlight, Context Menu, and Copy

**Files:**
- Modify: `src/app.rs`
- Create: `docs/manual-text-selection-acceptance.md`
- Test: `src/app.rs`

**Interfaces:**
- Consumes: selection state + text cache.
- Produces: on-screen selection highlights, Ctrl/Cmd+C copy, right-click Copy menu.

- [ ] **Step 1: Write failing test for selected rect merge helper**

Add to `src/app.rs` tests:

```rust
#[test]
fn merge_adjacent_rects_on_same_line() {
    let rects = vec![
        egui::Rect::from_min_max(egui::pos2(0.0,0.0), egui::pos2(10.0,10.0)),
        egui::Rect::from_min_max(egui::pos2(10.0,0.0), egui::pos2(20.0,10.0)),
        egui::Rect::from_min_max(egui::pos2(30.0,0.0), egui::pos2(40.0,10.0)),
    ];
    let merged = merge_selection_rects(rects);
    assert_eq!(merged.len(), 2);
}
```

- [ ] **Step 2: Run test to verify fail**

Run: `cargo test merge_adjacent_rects_on_same_line -- --nocapture`
Expected: FAIL missing helper.

- [ ] **Step 3: Implement highlight drawing, copy, and context menu**

Add helper:

```rust
fn merge_selection_rects(mut rects: Vec<egui::Rect>) -> Vec<egui::Rect> {
    if rects.is_empty() { return rects; }
    rects.sort_by(|a, b| a.min.y.partial_cmp(&b.min.y).unwrap().then(a.min.x.partial_cmp(&b.min.x).unwrap()));
    let mut out: Vec<egui::Rect> = Vec::new();
    for r in rects {
        if let Some(last) = out.last_mut() {
            let same_line = (last.min.y - r.min.y).abs() < 0.5 && (last.max.y - r.max.y).abs() < 0.5;
            let touching = r.min.x <= last.max.x + 0.5;
            if same_line && touching {
                *last = egui::Rect::from_min_max(last.min, egui::pos2(last.max.x.max(r.max.x), last.max.y.max(r.max.y)));
                continue;
            }
        }
        out.push(r);
    }
    out
}
```

In `render_doc`, after search highlights, draw selection highlights for pages in selection range. Build rects from selected chars in cache; map with bounds origin and zoom; merge and paint with `Color32::from_rgba_unmultiplied(80, 140, 255, 80)`.

In `update`, handle `Ctrl/Cmd+C`:

```rust
let copy_pressed = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::C));
if copy_pressed { /* if Ready and selection exists, assemble text and ctx.copy_text */ }
```

Add right-click context menu over selected text: on secondary click within selection rect, show `ui.menu_button`/`response.context_menu` with `Copy`.

Create `docs/manual-text-selection-acceptance.md` checklist covering drag, double-click word, triple-click line, cross-page selection, Ctrl/Cmd+C, right-click Copy, zoom/scroll persistence, clear on click/doc switch, no-text page safety.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test merge_adjacent_rects_on_same_line -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/app.rs docs/manual-text-selection-acceptance.md
git commit -m "feat: render text selection and copy"
```

### Task 6: Full Verification and Final Review

**Files:**
- Modify: any files needed for fixes found during verification
- Test: full workspace

**Interfaces:**
- Consumes: all previous tasks.
- Produces: passing tests, clean build, manual acceptance checklist.

- [ ] **Step 1: Run focused selection tests**

Run: `cargo test selection -- --nocapture`
Expected: PASS.

- [ ] **Step 2: Run full test suite**

Run: `cargo test`
Expected: PASS, 0 failed.

- [ ] **Step 3: Run fmt and clippy**

Run: `cargo fmt --check`
Expected: PASS or fix formatting drift.

Run: `cargo clippy --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 4: Manual smoke**

Run: `cargo run`
Verify with `docs/manual-text-selection-acceptance.md`.

- [ ] **Step 5: Commit verification/fixes if any**

```bash
git add -A
git commit -m "chore: verify text selection and copy"
```

Only create this commit if there are actual verification fixes/docs updates to include.
