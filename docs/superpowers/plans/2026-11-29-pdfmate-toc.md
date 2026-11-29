# PdfMate TOC Sidebar Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a collapsible, resizable TOC sidebar that shows PDF outline as a tree, jumps to pages on click, and highlights the active item by current visible page.

**Architecture:** The document worker extracts MuPDF outline into plain `TocNode` DTOs during open and sends them with `Opened`; the egui UI stores TOC state in `DocView`, renders a left `SidePanel` tree, and uses pure logic to map current page to active TOC item. All MuPDF access remains on the worker thread.

**Tech Stack:** Rust, `eframe`/`egui 0.27`, `mupdf 0.4.x` (`Document::outlines()` / `Outline`), existing worker protocol, `cargo test`.

**Spec:** `docs/superpowers/specs/2026-11-29-pdfmate-toc-design.md`

## Global Constraints

- **Scope:** TOC sidebar only; no thumbnails, no TOC search/filter, no bookmark editing, no intra-page y-offset jump.
- **Threading:** MuPDF outline extraction runs only on document worker thread; UI receives plain DTOs only.
- **Resilience:** Outline extraction/resolution failures must not fail document open; unreadable/unsupported targets degrade to `page_index: None`.
- **UI behavior:** Sidebar is collapsible and mouse-resizable (min 180px, max 480px, default ~260px). Tree supports multi-level expand/collapse.
- **Navigation:** Clicking a TOC item with `page_index` scrolls to page top at current zoom.
- **Highlight:** Active TOC item follows current visible page as nearest preceding jumpable TOC entry in document order.
- **No placeholders:** every step includes concrete code/commands.

## Review Focus

- **No-outline / outline extraction failure:** opening a normal PDF with no outline or a broken outline must still open the document and show an empty TOC state, not a fatal error.
- **Unresolvable TOC destination:** nodes with unsupported destinations remain visible but non-jumpable (`page_index: None`) without panic or bad jump.
- **Current-page highlight drift:** fast scrolling/page changes should highlight the nearest preceding jumpable TOC item, never an out-of-bounds item or stale selection.
- **Sidebar resize/collapse layout:** resizing/collapsing TOC must not break document viewport rendering, scroll offset, or render request dispatch.
- **Worker thread boundary:** outline extraction must not move MuPDF objects into UI; only plain `TocNode` DTO crosses channel.

---

## File Structure

```text
src/
  engine/
    doc.rs              # add outline extraction method returning plain TocNode DTOs
    mod.rs              # export toc module
    toc.rs              # TocNode DTO + outline conversion helpers
  task/
    protocol.rs         # add toc: Vec<TocNode> to WorkerEvent::Opened
    worker.rs           # extract outline on open, tolerate failures
  ui/
    mod.rs              # export toc module
    toc.rs              # TOC pure logic: flatten, active item, jump target helpers
    toolbar.rs          # add TOC toggle button/action
  app.rs                # DocView TOC state, sidebar rendering, jump/highlight wiring
tests/
  engine_toc.rs         # integration test for outline extraction/no-outline behavior (fixture-dependent)
```

Responsibilities:
- `engine/toc.rs`: plain DTO and conversion from `mupdf::Outline`.
- `engine/doc.rs`: worker-safe extraction API.
- `task/protocol.rs` + `worker.rs`: transport TOC DTO on open.
- `ui/toc.rs`: pure TOC selection/mapping logic, testable without egui context.
- `app.rs`: egui sidebar state/rendering and jump behavior.

---

### Task 1: TOC DTO and Active-Item Pure Logic

**Files:**
- Create: `src/engine/toc.rs`
- Modify: `src/engine/mod.rs`
- Create: `src/ui/toc.rs`
- Modify: `src/ui/mod.rs`
- Test: `src/engine/toc.rs`, `src/ui/toc.rs`

**Interfaces:**
- Produces: `pub struct TocNode { pub id: u32, pub title: String, pub page_index: Option<usize>, pub children: Vec<TocNode> }`
- Produces: `pub fn flatten_jumpable(nodes: &[TocNode]) -> Vec<(u32, usize)>` (preorder `(id,page_index)`)
- Produces: `pub fn active_toc_id(nodes: &[TocNode], current_page: usize) -> Option<u32>`

- [ ] **Step 1: Write failing tests for DTO helpers and active item mapping**

Create `src/engine/toc.rs`:
```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocNode {
    pub id: u32,
    pub title: String,
    pub page_index: Option<usize>,
    pub children: Vec<TocNode>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toc_node_holds_children() {
        let node = TocNode {
            id: 1,
            title: "Root".to_string(),
            page_index: Some(0),
            children: vec![TocNode {
                id: 2,
                title: "Child".to_string(),
                page_index: Some(1),
                children: vec![],
            }],
        };
        assert_eq!(node.children.len(), 1);
    }
}
```

Create `src/ui/toc.rs`:
```rust
use crate::engine::toc::TocNode;

pub fn flatten_jumpable(nodes: &[TocNode]) -> Vec<(u32, usize)> {
    unimplemented!()
}

pub fn active_toc_id(nodes: &[TocNode], current_page: usize) -> Option<u32> {
    unimplemented!()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<TocNode> {
        vec![
            TocNode { id: 1, title: "A".into(), page_index: Some(0), children: vec![
                TocNode { id: 2, title: "A1".into(), page_index: Some(2), children: vec![] },
            ]},
            TocNode { id: 3, title: "B".into(), page_index: Some(5), children: vec![] },
            TocNode { id: 4, title: "C".into(), page_index: None, children: vec![] },
        ]
    }

    #[test]
    fn flatten_jumpable_returns_preorder_jumpable_nodes() {
        assert_eq!(flatten_jumpable(&sample()), vec![(1, 0), (2, 2), (3, 5)]);
    }

    #[test]
    fn active_toc_id_selects_nearest_preceding_jumpable_item() {
        let nodes = sample();
        assert_eq!(active_toc_id(&nodes, 0), Some(1));
        assert_eq!(active_toc_id(&nodes, 3), Some(2));
        assert_eq!(active_toc_id(&nodes, 99), Some(3));
    }

    #[test]
    fn active_toc_id_returns_none_when_no_jumpable_items() {
        let nodes = vec![TocNode { id: 1, title: "X".into(), page_index: None, children: vec![] }];
        assert_eq!(active_toc_id(&nodes, 0), None);
    }
}
```

Update `src/engine/mod.rs` and `src/ui/mod.rs` to export `toc`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test toc`
Expected: FAIL with `not implemented` in `ui::toc`.

- [ ] **Step 3: Implement minimal pure logic**

Implement `flatten_jumpable` as preorder DFS pushing `(id, page_index)` when present. Implement `active_toc_id` by scanning flattened jumpable items and keeping last where `page <= current_page`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test toc`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/engine/mod.rs src/engine/toc.rs src/ui/mod.rs src/ui/toc.rs
git commit -m "feat: add TOC DTO and active item logic"
```

---

### Task 2: Worker Outline Extraction and Protocol Transport

**Files:**
- Modify: `src/task/protocol.rs`
- Modify: `src/task/worker.rs`
- Modify: `src/engine/doc.rs`
- Test: `src/task/worker.rs`, `tests/engine_toc.rs` (optional if fixture available)

**Interfaces:**
- Consumes: `mupdf::Document::outlines()` on worker thread.
- Produces: `WorkerEvent::Opened { page_count, page_sizes_pt, failed_pages, toc: Vec<TocNode> }`
- Produces: `PdfDoc::toc(&self) -> Vec<TocNode>` or `extract_toc(&mupdf::Document) -> Vec<TocNode>` (worker-only helper).

- [ ] **Step 1: Write failing worker test for toc in Opened event**

Modify `src/task/worker.rs` test `worker_opens_and_renders_page` to match:
```rust
match msg {
    WorkerEvent::Opened { page_count, toc, .. } => {
        assert!(page_count >= 1);
        assert!(toc.is_empty() || !toc.is_empty()); // compiles; then replace with real expectation below
    }
    other => panic!("expected Opened, got {other:?}"),
}
```
Then make it concrete: for `tests/fixtures/small.pdf` (no outline), assert `toc.is_empty()`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test worker_opens_and_renders_page`
Expected: FAIL because `Opened` pattern/fields changed.

- [ ] **Step 3: Implement outline extraction and protocol change**

Update `src/task/protocol.rs`:
```rust
Opened {
    page_count: usize,
    page_sizes_pt: Vec<(f32, f32)>,
    failed_pages: Vec<usize>,
    toc: Vec<crate::engine::toc::TocNode>,
},
```

In `src/engine/toc.rs` add conversion:
```rust
pub fn from_mupdf_outline(nodes: &[mupdf::Outline], next_id: &mut u32) -> Vec<TocNode> {
    nodes
        .iter()
        .map(|n| {
            let id = *next_id;
            *next_id += 1;
            let title = if n.title.trim().is_empty() { "Untitled".to_string() } else { n.title.clone() };
            let page_index = n.page.map(|p| p as usize);
            let children = from_mupdf_outline(&n.down, next_id);
            TocNode { id, title, page_index, children }
        })
        .collect()
}
```

In `src/engine/doc.rs` add:
```rust
pub fn toc(&self) -> Vec<crate::engine::toc::TocNode> {
    match self.doc.outlines() {
        Ok(outlines) => {
            let mut next_id = 1u32;
            crate::engine::toc::from_mupdf_outline(&outlines, &mut next_id)
        }
        Err(e) => {
            log::warn!("failed to read outline: {e}");
            vec![]
        }
    }
}
```

In `src/task/worker.rs` open handling, get `let toc = opened.toc();` and include it in `WorkerEvent::Opened`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test worker`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/engine/doc.rs src/engine/toc.rs src/task/protocol.rs src/task/worker.rs
git commit -m "feat: extract PDF outline into worker Opened event"
```

---

### Task 3: App TOC State, Sidebar, Jump, and Highlight

**Files:**
- Modify: `src/app.rs`
- Modify: `src/ui/toolbar.rs`
- Modify: `src/ui/toc.rs` (add any pure helper needed for rendering/jump lookup)
- Test: `src/ui/toc.rs`, `src/app.rs` (pure helper tests), manual UI

**Interfaces:**
- Consumes: `WorkerEvent::Opened.toc`, `active_toc_id`, `flatten_jumpable`.
- Produces: `DocView` fields `toc`, `toc_visible`, `toc_expanded`; toolbar action `toggle_toc`; sidebar render with jump and active highlight.

- [ ] **Step 1: Add failing tests for any new pure helpers**

If you add a helper like `fn toc_contains_page(nodes: &[TocNode], id: u32) -> Option<usize>`, write its test first in `src/ui/toc.rs`. Keep UI painting logic manual.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test ui::toc`
Expected: FAIL for new helper only.

- [ ] **Step 3: Implement TOC UI state and rendering**

Update `src/ui/toolbar.rs` `ToolbarAction` to include `toggle_toc: bool` and add a `TOC` button.

Update `src/app.rs` `DocView`:
```rust
toc: Vec<crate::engine::toc::TocNode>,
toc_visible: bool,
toc_expanded: std::collections::HashSet<u32>,
```
Initialize on Opened. Default `toc_visible = true` (or false; pick one and be consistent - use true for discoverability) and expand first-level ids.

Add left side panel before CentralPanel when `toc_visible`:
```rust
egui::SidePanel::left("toc_panel")
    .resizable(true)
    .default_width(260.0)
    .width_range(180.0..=480.0)
    .show(ctx, |ui| { /* tree */ });
```

Render tree recursively. For clickable node with `page_index`, on click compute page top y in screen coords and scroll document. For highlight, compute `active_toc_id(&view.toc, view.current_page)` and style matching row.

- [ ] **Step 4: Run tests and manual smoke**

Run: `cargo test`
Expected: PASS.

Manual: open a PDF with outline and one without; toggle TOC; resize; expand/collapse; click jump; scroll highlight.

- [ ] **Step 5: Commit**

```bash
git add src/app.rs src/ui/toc.rs src/ui/toolbar.rs
git commit -m "feat: add TOC sidebar with jump and active highlight"
```

---

### Task 4: Hardening, Fixtures, and Manual Acceptance

**Files:**
- Modify: `src/engine/doc.rs` (if needed for robustness)
- Modify: `src/app.rs` (empty/none jumpable states)
- Create: `docs/manual-toc-acceptance.md`
- Test: `cargo test`, manual acceptance

**Interfaces:**
- Produces: graceful no-outline/no-jumpable behavior; documented acceptance checklist.

- [ ] **Step 1: Add/adjust tests for no-outline or non-jumpable behavior**

Add unit test in `src/ui/toc.rs` for nodes with `page_index: None` not producing active id beyond jumpable entries. Add worker test ensuring no-outline fixture yields empty toc.

- [ ] **Step 2: Run tests to verify they pass/fail as expected during TDD**

Run: `cargo test toc`
Expected: PASS after implementation.

- [ ] **Step 3: Implement hardening**

- Outline extraction returns empty vec on error (already planned); confirm log warning.
- Non-jumpable nodes render disabled/dimmed and do not scroll.
- TOC empty state shows "No outline".
- Resizing/collapsing TOC does not affect render request logic (viewport uses central panel width).

- [ ] **Step 4: Add manual acceptance checklist**

Create `docs/manual-toc-acceptance.md`:
```markdown
# PdfMate TOC Manual Acceptance

- [ ] Open a PDF with outline: TOC tree appears.
- [ ] Toggle TOC button hides/shows sidebar.
- [ ] Sidebar can be resized by mouse drag.
- [ ] Multi-level nodes expand/collapse.
- [ ] Clicking TOC entry jumps to target page.
- [ ] Scrolling document updates active TOC highlight.
- [ ] PDF without outline shows "No outline" and remains readable.
- [ ] TOC failures do not prevent document open.
```

- [ ] **Step 5: Run full verification and commit**

Run: `cargo test`
Expected: PASS.

```bash
git add src docs/manual-toc-acceptance.md
git commit -m "test: harden TOC behavior and add acceptance checklist"
```

---

## Self-Review Notes

- **Spec coverage:** worker-extracted DTO (Tasks 1,2), collapsible+resizable+tree sidebar (Task 3), click jump (Task 3), current visible page highlight (Tasks 1,3), no-outline/unresolvable target tolerance (Tasks 2,4), MuPDF thread boundary (Task 2).
- **Placeholder scan:** no TBD/TODO/fill-in-later; code blocks provided for key interfaces/tests.
- **Type consistency:** `TocNode` defined once in `src/engine/toc.rs` and used everywhere; `WorkerEvent::Opened` gains `toc` field consistently.
- **Review focus mapping:** no-outline/extraction failure -> Tasks 2,4; unresolvable destination -> Tasks 1,4; highlight drift -> Tasks 1,3; sidebar resize/collapse layout -> Task 3 manual+hardening; worker thread boundary -> Task 2.

## Execution Handoff

Plan complete and saved to `docs/superpowers/plans/2026-11-29-pdfmate-toc.md`. Please review the plan. Which execution approach would you prefer?

- **Subagent-driven** - A fresh subagent implements each task and a fresh reviewer checks it before the next one starts, then a whole-branch review at the end. Most thorough; costs a fresh context per task and per review.
- **Native** - I implement every task myself in this session, the way this harness runs work, then one fresh reviewer on the most capable model checks the whole branch. Cheapest and fastest; no independent review until the end. Runs well with a mid-tier session model, since the plan carries the design.

For this plan I recommend **Native**, because the feature is moderate (4 tasks) and builds directly on the existing worker/app patterns with clear pure-logic tests; a single end review is sufficient. Does the plan capture what you want, and which approach should we use?
