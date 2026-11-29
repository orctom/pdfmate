# PdfMate MVP Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a minimal desktop PDF reader that opens large scanned PDFs quickly, renders visible pages on demand in a continuous vertical scroll view, and keeps memory bounded with LRU eviction.

**Architecture:** A single-document worker thread owns all MuPDF operations and sends RGBA render results over channels; the eframe/egui UI thread owns layout, viewport calculation, request dedup, bitmap/texture LRU cache, and painting. Engine, cache, task, and UI layers are separated so rendering never blocks the UI.

**Tech Stack:** Rust (stable), `eframe`/`egui`, `mupdf`/`mupdf-rs` (pin version during Task 1 and verify API), `rfd` for native file dialogs, `crossbeam-channel` or `std::sync::mpsc`, `image`/plain RGBA buffers for pixel transport, `cargo test`.

**Spec:** `docs/superpowers/specs/2026-11-29-pdfmate-mvp-design.md`

## Global Constraints

- **MVP scope only:** open PDF, show page count, continuous vertical scroll, zoom (wheel/+/-/fit-width), on-demand viewport render, byte-budget LRU eviction, off-UI-thread render/decode, per-page failure isolation.
- **Out of scope:** thumbnails, full-text search/indexing, mmap, custom font fallback, annotations/bookmarks/outline, dual-page mode, packaging scripts.
- **Target workload:** scanned/image-heavy large PDFs; architecture must favor bounded memory over eager loading.
- **Open path:** opening a document reads metadata/structure only; do not preload or pre-render all pages.
- **MuPDF threading:** `Document/Page/Pixmap` operations run only on the document worker thread; UI thread never owns MuPDF objects.
- **Cache:** bitmap cache keyed by `(page_index, scale_bucket)` with configurable byte budget; initial default 256MB; eviction drops pixel buffers and egui textures.
- **Error handling:** open failures show error state; page render failures show per-page placeholder/error; no `unwrap`/panic on untrusted PDF paths in UI flow.
- **HiDPI:** render size includes `pixels_per_point`; clamp extreme render dimensions/pixel count.
- **License:** MuPDF AGPL noted; MVP intent is open source/internal use.

## Review Focus

- **Rapid scroll + zoom churn:** old in-flight render results must not overwrite the current page at a new scale; stale results are discarded.
- **Large scanned page at high zoom:** render request must be clamped/rejected safely before allocating a giant pixmap; app stays alive and shows page error.
- **Worker death or channel disconnect:** UI transitions to a visible error/recoverable state instead of hanging or panicking on `recv/send`.
- **Cache eviction during display:** evicting a visible/nearby texture must release memory and allow rerender without dangling texture handles or layout jumps.
- **Corrupt/problem page in an otherwise valid PDF:** only that page shows failure placeholder; surrounding pages and document navigation continue to work.

---

## File Structure

```text
pdfmate/
├── Cargo.toml
├── .gitignore
├── docs/superpowers/specs/2026-11-29-pdfmate-mvp-design.md
├── docs/superpowers/plans/2026-11-29-pdfmate-mvp.md
├── tests/
│   └── fixtures/
│       └── small.pdf              # tiny generated/committed PDF fixture for engine tests
└── src/
    ├── main.rs                    # eframe startup
    ├── app.rs                     # AppState, UI event handling, frame update
    ├── ui/
    │   ├── mod.rs
    │   ├── viewport.rs            # visible range + prefetch calculation
    │   ├── scroll.rs              # page y layout helpers
    │   └── toolbar.rs             # top bar controls/status
    ├── engine/
    │   ├── mod.rs
    │   ├── error.rs               # EngineError
    │   ├── doc.rs                 # PdfDoc open/metadata/render
    │   └── render.rs              # RenderedPage value object
    ├── cache/
    │   ├── mod.rs
    │   └── bitmap_lru.rs          # byte-budget LRU for RGBA/texture entries
    ├── task/
    │   ├── mod.rs
    │   ├── protocol.rs            # Command/Result/RenderKey/request id
    │   └── worker.rs              # document worker thread loop
    └── util/
        ├── mod.rs
        └── clamp.rs               # render pixel guard helpers
```

Responsibilities:
- `engine` wraps MuPDF and returns plain data/errors.
- `task` owns worker lifecycle and message protocol.
- `cache` owns eviction policy and byte accounting.
- `ui` computes layout/viewport and paints.
- `app` wires everything together.

---

### Task 1: Scaffold Project and Smoke-Run eframe

**Files:**
- Create: `Cargo.toml`
- Create: `.gitignore`
- Create: `src/main.rs`
- Create: `src/app.rs`
- Create: `src/ui/mod.rs`
- Create: `src/engine/mod.rs`
- Create: `src/cache/mod.rs`
- Create: `src/task/mod.rs`
- Create: `src/util/mod.rs`
- Test: manual `cargo run`

**Interfaces:**
- Consumes: none.
- Produces: `crate::app::PdfMateApp` implementing `eframe::App`; module skeletons for later tasks.

- [ ] **Step 1: Initialize git and create Cargo project skeleton**

Run:
```bash
cd /Users/orctom/workspace-hao/pdfmate
git init
git add docs/superpowers/specs/2026-11-29-pdfmate-mvp-design.md docs/superpowers/plans/2026-11-29-pdfmate-mvp.md
git commit -m "docs: add pdfmate MVP spec and plan"
```
Expected: git repo initialized; docs committed.

- [ ] **Step 2: Write Cargo.toml with pinned baseline deps**

```toml
[package]
name = "pdfmate"
version = "0.1.0"
edition = "2021"

[dependencies]
eframe = { version = "0.27", default-features = true }
egui = "0.27"
rfd = "0.14"
crossbeam-channel = "0.5"
thiserror = "1"
log = "0.4"
env_logger = "0.11"

# Pin and verify API during implementation; adjust to latest compatible mupdf-rs if needed.
mupdf = "0.4"

[dev-dependencies]
tempfile = "3"
```

- [ ] **Step 3: Write .gitignore**

```gitignore
/target
.DS_Store
```

- [ ] **Step 4: Write minimal app and main**

`src/main.rs`:
```rust
mod app;
mod cache;
mod engine;
mod task;
mod ui;
mod util;

fn main() -> eframe::Result<()> {
    env_logger::init();
    let options = eframe::NativeOptions::default();
    eframe::run_native(
        "PdfMate",
        options,
        Box::new(|_cc| Box::new(app::PdfMateApp::new())),
    )
}
```

`src/app.rs`:
```rust
use eframe::egui;

#[derive(Default)]
pub struct PdfMateApp;

impl PdfMateApp {
    pub fn new() -> Self {
        Self
    }
}

impl eframe::App for PdfMateApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.heading("PdfMate MVP");
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.label("Open a PDF to begin.");
        });
    }
}
```

Create empty module files `src/ui/mod.rs`, `src/engine/mod.rs`, `src/cache/mod.rs`, `src/task/mod.rs`, `src/util/mod.rs`.

- [ ] **Step 5: Run smoke build**

Run: `cargo run`
Expected: window opens with "PdfMate MVP" heading; no panic.

- [ ] **Step 6: Commit**

```bash
git add Cargo.toml .gitignore src/main.rs src/app.rs src/ui/mod.rs src/engine/mod.rs src/cache/mod.rs src/task/mod.rs src/util/mod.rs
git commit -m "chore: scaffold pdfmate eframe app"
```

---

### Task 2: Viewport and Layout Pure Logic

**Files:**
- Create: `src/ui/viewport.rs`
- Create: `src/ui/scroll.rs`
- Modify: `src/ui/mod.rs`
- Test: `src/ui/viewport.rs` (unit tests), `src/ui/scroll.rs` (unit tests)

**Interfaces:**
- Consumes: page sizes in points, scroll_y, viewport height, zoom, prefetch.
- Produces: `pub fn visible_page_range(...) -> std::ops::RangeInclusive<usize>`; `pub fn page_y_offsets(page_heights_pt: &[f32], gap_pt: f32) -> Vec<f32>`; `pub fn total_height(page_heights_pt: &[f32], gap_pt: f32) -> f32`.

- [ ] **Step 1: Write failing tests for page offsets and visible range**

`src/ui/scroll.rs`:
```rust
pub fn page_y_offsets(page_heights_pt: &[f32], gap_pt: f32) -> Vec<f32> {
    unimplemented!()
}

pub fn total_height(page_heights_pt: &[f32], gap_pt: f32) -> f32 {
    unimplemented!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_offsets_with_gap() {
        let offsets = page_y_offsets(&[100.0, 200.0, 50.0], 10.0);
        assert_eq!(offsets, vec![0.0, 110.0, 320.0]);
    }

    #[test]
    fn computes_total_height() {
        assert_eq!(total_height(&[100.0, 200.0, 50.0], 10.0), 370.0);
    }
}
```

`src/ui/viewport.rs`:
```rust
pub fn visible_page_range(
    page_tops: &[f32],
    page_heights: &[f32],
    scroll_y: f32,
    viewport_h: f32,
    prefetch: usize,
) -> std::ops::RangeInclusive<usize> {
    unimplemented!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_visible_pages_and_prefetch() {
        let tops = vec![0.0, 110.0, 320.0];
        let heights = vec![100.0, 200.0, 50.0];
        let range = visible_page_range(&tops, &heights, 120.0, 100.0, 1);
        assert_eq!(range, 0..=2);
    }

    #[test]
    fn clamps_prefetch_at_edges() {
        let tops = vec![0.0, 100.0, 200.0];
        let heights = vec![100.0, 100.0, 100.0];
        let range = visible_page_range(&tops, &heights, 0.0, 50.0, 2);
        assert_eq!(range, 0..=2);
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test ui::`
Expected: FAIL with `not implemented`.

- [ ] **Step 3: Implement minimal layout and viewport logic**

Implement `page_y_offsets`, `total_height`, and `visible_page_range` with simple iteration; clamp empty doc to `0..=0` only when non-empty, otherwise return caller-handled empty range (use `Option<RangeInclusive<usize>>` if preferred; update tests accordingly before implementation).

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test ui::`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/ui/mod.rs src/ui/viewport.rs src/ui/scroll.rs
git commit -m "feat: add viewport and scroll layout calculations"
```

---

### Task 3: Byte-Budget Bitmap LRU Cache

**Files:**
- Create: `src/cache/bitmap_lru.rs`
- Modify: `src/cache/mod.rs`
- Test: `src/cache/bitmap_lru.rs`

**Interfaces:**
- Consumes: `RenderKey { page_index: u32, scale_bucket: u32 }`, RGBA bytes/size, byte budget.
- Produces: `BitmapLruCache<V>` or specialized `BitmapCache` with `get`, `put`, `len_bytes`, `evict_if_needed`; eviction callback or returned evicted entries for texture release.

- [ ] **Step 1: Write failing tests for byte-budget eviction**

```rust
use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

#[test]
fn evicts_least_recently_used_until_under_budget() {
    let dropped = Arc::new(AtomicUsize::new(0));
    let mut cache = BitmapLruCache::new(10);
    cache.put("a", vec![0u8; 4], dropped.clone());
    cache.put("b", vec![0u8; 4], dropped.clone());
    cache.put("c", vec![0u8; 4], dropped.clone()); // should evict "a"
    assert!(cache.get(&"a").is_none());
    assert!(cache.get(&"b").is_some());
    assert!(cache.get(&"c").is_some());
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test cache::bitmap_lru`
Expected: FAIL (missing type/function).

- [ ] **Step 3: Implement minimal byte-budget LRU**

Implement with `VecDeque`/`IndexMap`/`HashMap + linked order` (pick one dependency-free/simple approach; add `indexmap` only if needed). Track bytes per entry and total bytes. On `put`, update existing or insert; evict from LRU end while `total_bytes > budget`. On eviction, invoke drop callback.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test cache::bitmap_lru`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/cache/mod.rs src/cache/bitmap_lru.rs
git commit -m "feat: add byte-budget bitmap LRU cache"
```

---

### Task 4: Engine Error, Render Value, and PdfDoc Wrapper

**Files:**
- Create: `src/engine/error.rs`
- Create: `src/engine/render.rs`
- Create: `src/engine/doc.rs`
- Modify: `src/engine/mod.rs`
- Create: `tests/fixtures/small.pdf` (tiny fixture; generate via script or minimal valid PDF bytes in test helper)
- Test: `src/engine/doc.rs` or `tests/engine_open_render.rs`

**Interfaces:**
- Consumes: PDF file path, page index, scale bucket / matrix.
- Produces: `EngineError`, `RenderedPage { page_index, scale_bucket, width, height, rgba }`, `PdfDoc::open(path) -> Result<PdfDoc, EngineError>`, `page_count()`, `page_size_pt(index)`, `render_page(index, scale, pixels_per_point) -> Result<RenderedPage, EngineError>`.

- [ ] **Step 1: Write failing engine tests**

Create a small valid PDF fixture in `tests/fixtures/small.pdf`. Add a test:

```rust
#[test]
fn opens_pdf_and_reads_page_count() {
    let doc = pdfmate::engine::doc::PdfDoc::open("tests/fixtures/small.pdf").unwrap();
    assert!(doc.page_count() >= 1);
}
```

Add render test asserting returned RGBA length is `width * height * 4`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test engine -- --nocapture`
Expected: FAIL because engine API/wrapper missing.

- [ ] **Step 3: Implement PdfDoc wrapper over mupdf-rs**

Implement `PdfDoc` as worker-owned wrapper. Use `mupdf::Document::open` (verify actual crate API name; adapt). For render: load page, determine bounds, build matrix for scale and pixels_per_point, render to pixmap RGBA8, copy bytes into `RenderedPage`, drop pixmap/page before return. Clamp max pixels in `util::clamp`.

```rust
pub struct PdfDoc {
    doc: mupdf::Document,
}

impl PdfDoc {
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self, EngineError> { ... }
    pub fn page_count(&self) -> usize { ... }
    pub fn page_size_pt(&self, index: usize) -> Result<(f32, f32), EngineError> { ... }
    pub fn render_page(&self, index: usize, scale_bucket: u32, pixels_per_point: f32) -> Result<RenderedPage, EngineError> { ... }
}
```

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test engine -- --nocapture`
Expected: PASS on dev machine with MuPDF available.

- [ ] **Step 5: Commit**

```bash
git add src/engine src/util tests/fixtures/small.pdf Cargo.toml Cargo.lock
git commit -m "feat: add mupdf engine wrapper"
```

---

### Task 5: Worker Protocol and Document Worker Thread

**Files:**
- Create: `src/task/protocol.rs`
- Create: `src/task/worker.rs`
- Modify: `src/task/mod.rs`
- Test: `src/task/worker.rs` or integration test with small fixture

**Interfaces:**
- Consumes: `Command::Open(PathBuf)`, `Command::Render(RenderKey, request_id, pixels_per_point)`, `Command::Close`.
- Produces: `Result::Opened { page_count, page_sizes_pt }`, `Result::PageReady(RenderedPage, request_id)`, `Result::PageFailed { key, request_id, error }`, `Result::Fatal(String)`; `spawn_worker() -> WorkerHandle`.

- [ ] **Step 1: Write failing worker test**

```rust
#[test]
fn worker_opens_and_renders_page() {
    let handle = spawn_worker();
    handle.cmd_tx.send(Command::Open("tests/fixtures/small.pdf".into())).unwrap();
    // assert Opened received
    // send Render and assert PageReady
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test worker`
Expected: FAIL.

- [ ] **Step 3: Implement protocol and worker loop**

Worker owns `Option<PdfDoc>`. For each command:
- `Open`: open doc, read page sizes, send `Opened`.
- `Render`: if doc missing send error; else render and send `PageReady/PageFailed`.
- `Close`: break loop and drop doc.
Wrap command handling in `catch_unwind` where practical; on panic send `Fatal`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test worker`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/task
git commit -m "feat: add document render worker"
```

---

### Task 6: App Integration - Open, Viewport Render, Draw

**Files:**
- Modify: `src/app.rs`
- Modify: `src/ui/mod.rs`
- Create: `src/ui/toolbar.rs`
- Test: manual run with `tests/fixtures/small.pdf` and a large local scanned PDF

**Interfaces:**
- Consumes: worker results, viewport/layout functions, bitmap LRU cache.
- Produces: interactive MVP UI; open file -> metadata -> visible page requests -> texture paint.

- [ ] **Step 1: Implement AppState and DocView**

Add states `Empty`, `Opening`, `Ready`, `Error`. `DocView` holds meta, scroll/zoom, inflight set, bitmap cache, worker handle, texture handles.

- [ ] **Step 2: Wire Open dialog and worker Open command**

Use `rfd::FileDialog::new().add_filter("PDF", &["pdf"]).pick_file()`. On selection, close old worker, clear state, spawn worker, send `Open`.

- [ ] **Step 3: Poll worker results each frame**

In `update`, drain `result_rx.try_recv()`:
- `Opened`: compute offsets/total height, enter Ready.
- `PageReady`: if key still wanted or recently wanted, insert RGBA into bitmap cache; clear inflight; `ctx.request_repaint()`.
- `PageFailed`: record failure; clear inflight.
- `Fatal/disconnect`: set Error/WorkerDead.

- [ ] **Step 4: Compute viewport and dispatch render requests**

For visible+prefetch keys not in cache and not inflight, send `Render`. Prioritize visible pages by sorting keys by distance from center.

- [ ] **Step 5: Paint placeholders and textures**

For each page in visible range, compute screen rect. If texture exists draw image; else if bitmap exists upload via `ctx.load_texture`; else draw placeholder. Keep layout stable using page metadata.

- [ ] **Step 6: Manual smoke test**

Run: `cargo run`
Expected: can open small PDF, scroll, see placeholders replaced by pages.

- [ ] **Step 7: Commit**

```bash
git add src/app.rs src/ui
git commit -m "feat: render visible PDF pages in continuous scroll view"
```

---

### Task 7: Zoom, Fit Width, Debounce, and Stale-Result Guards

**Files:**
- Modify: `src/app.rs`
- Modify: `src/task/protocol.rs`
- Modify: `src/cache/bitmap_lru.rs` (if key/lookup helpers needed)
- Test: unit tests for scale bucket/stale guard; manual zoom test

**Interfaces:**
- Consumes: current zoom, viewport width, page width, request ids/generations.
- Produces: `scale_bucket_for_zoom(zoom) -> u32`, fit-width zoom calculation, debounce behavior, stale result discard.

- [ ] **Step 1: Write failing tests for scale bucket and stale guard**

```rust
#[test]
fn quantizes_zoom_to_bucket() {
    assert_eq!(scale_bucket_for_zoom(1.01), 100);
    assert_eq!(scale_bucket_for_zoom(1.26), 130);
}

#[test]
fn stale_generation_is_discarded() {
    assert!(!is_current(2, 3));
}
```

- [ ] **Step 2: Run tests to verify fail**

Run: `cargo test zoom` (or specific module)
Expected: FAIL.

- [ ] **Step 3: Implement zoom controls and debounce**

Add toolbar +/- , percentage label, Fit Width. Ctrl+wheel adjusts zoom. On zoom change update layout immediately; record pending zoom request time; after 120ms send render requests for new bucket. Keep old textures for stretch-draw fallback when same page different bucket not ready.

- [ ] **Step 4: Add stale result/request guards**

Include `request_id` or `generation` in render commands/results. Ignore results whose generation is older than current zoom generation or whose key no longer relevant.

- [ ] **Step 5: Run tests and manual check**

Run: `cargo test`
Manual: open large scanned PDF, zoom in/out rapidly, scroll fast; no crash, no stale wrong-scale page stuck.

- [ ] **Step 6: Commit**

```bash
git add src/app.rs src/task/protocol.rs src/cache/bitmap_lru.rs
git commit -m "feat: add zoom controls and stale render guards"
```

---

### Task 8: Hardening, Acceptance Checklist, and Docs

**Files:**
- Modify: `src/engine/doc.rs`
- Modify: `src/task/worker.rs`
- Modify: `src/app.rs`
- Create: `docs/manual-mvp-acceptance.md`
- Test: `cargo test`, manual acceptance

**Interfaces:**
- Consumes: all previous modules.
- Produces: max pixel guard, worker-dead/error UI, per-page failure placeholder, manual acceptance checklist.

- [ ] **Step 1: Add max pixel guard test**

```rust
#[test]
fn rejects_huge_render_request() {
    let err = clamp_render_size(10000, 10000, 4096 * 4096).unwrap_err();
    assert!(matches!(err, ClampError::TooLarge));
}
```

- [ ] **Step 2: Implement guards and error UI**

- Clamp render pixel count; return `RenderFailed` for oversized request.
- On worker disconnect, show `Error`/banner with "Reopen" action.
- On per-page failure, cache/render a failure marker for that key to avoid infinite retry loop; allow retry on explicit reload.

- [ ] **Step 3: Add manual acceptance checklist**

`docs/manual-mvp-acceptance.md`:
```markdown
# PdfMate MVP Manual Acceptance

- [ ] Open a large scanned PDF: UI responsive, first pages appear progressively.
- [ ] Continuous vertical scroll across many pages works.
- [ ] Zoom with wheel/+/-/Fit Width works.
- [ ] Rapid scroll+zoom does not crash or show stale wrong page.
- [ ] Memory remains bounded during long scroll (LRU eviction active).
- [ ] Corrupt/problem page shows placeholder/error; other pages still render.
- [ ] Closing app releases worker without hang.
```

- [ ] **Step 4: Run full verification**

Run: `cargo test`
Expected: PASS.

Run: `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` (if clippy installed).
Expected: PASS or actionable warnings fixed.

- [ ] **Step 5: Commit**

```bash
git add src docs/manual-mvp-acceptance.md
git commit -m "chore: harden MVP rendering and add acceptance checklist"
```

---

## Self-Review Notes

- **Spec coverage:** open speed/metadata-only open (Tasks 4,5,6), continuous vertical scroll (Tasks 2,6), zoom/fit-width (Task 7), viewport on-demand render (Tasks 2,5,6), byte-budget LRU + release (Task 3,6), background worker (Task 5), per-page failure isolation (Tasks 4,5,6,8), HiDPI/pixel guard (Tasks 4,7,8), macOS runnable/cross-platform structure (Task 1, all).
- **Placeholders:** none intended; any `unimplemented!()` appears only in TDD "write failing test/run fail" steps before implementation.
- **Type consistency:** `RenderKey/RenderedPage/Command/Result` names must be finalized in Task 4/5 and reused consistently in Tasks 6-8; adjust references during implementation but keep signatures aligned.
- **Review focus mapping:** stale results -> Task 7 tests/guards; huge render clamp -> Task 8; worker death/disconnect -> Tasks 5,8; cache eviction release -> Task 3; corrupt page isolation -> Tasks 4,5,8.

## Execution Handoff

Plan complete and saved to `docs/superpowers/plans/2026-11-29-pdfmate-mvp.md`. Please review the plan. Which execution approach would you prefer?

- **Subagent-driven** - A fresh subagent implements each task and a fresh reviewer checks it before the next one starts, then a whole-branch review at the end. Most thorough; costs a fresh context per task and per review.
- **Native** - I implement every task myself in this session, the way this harness runs work, then one fresh reviewer on the most capable model checks the whole branch. Cheapest and fastest; no independent review until the end. Runs well with a mid-tier session model, since the plan carries the design.

For this plan I recommend **Subagent-driven**, because tasks have clear interfaces (engine/protocol/cache/UI) where a wrong boundary or stale-render bug would be costly, and independent review per task will catch integration mistakes early. Does the plan capture what you want, and which approach should we use?
