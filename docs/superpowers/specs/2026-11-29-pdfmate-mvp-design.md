# PdfMate MVP Design Spec

> Date: 2026-11-29  
> Status: Draft for review  
> Scope: Minimal readable MVP (Option 1)

## 1. Summary

Build a cross-platform desktop PDF reader (Windows, macOS Intel/Arm, Linux) focused on solving **slow open** and **high memory usage** for large PDFs. The MVP uses **Rust + `mupdf-rs` + `egui`/`eframe`** and prioritizes **scanned/image-heavy large PDFs**.

The core principle is: **open the document handle quickly, load/render pages on demand, keep strict LRU limits, and release MuPDF/bitmap resources promptly**. UI must never block on PDF decode/render work.

## 2. Goals and Non-Goals

### Goals (MVP)

- Open large PDFs quickly by reading document structure/metadata, not preloading all pages.
- Continuous vertical scrolling.
- Zoom controls (mouse wheel zoom, +/- , fit-width at minimum) with percentage display.
- Viewport-driven on-demand page rendering with prefetch buffer.
- Page/bitmap LRU cache with explicit capacity limit and resource release.
- Background worker for all MuPDF render/decode operations.
- Per-page failure isolation: one bad page does not crash the document.
- Runnable on macOS development environment; architecture must not block Windows/Linux later.

### Non-Goals (MVP)

- Thumbnail sidebar.
- Full-text search/indexing.
- mmap/custom MuPDF stream optimization.
- Font fallback customization.
- Annotations, bookmarks, outline, dual-page mode.
- Cross-platform packaging scripts/installers.

## 3. Confirmed Decisions

| Decision | Choice | Rationale |
|---|---|---|
| Milestone | Minimal readable MVP | Validate core performance architecture first. |
| Target workload | Scanned/image-heavy large PDFs | Highest memory/decode pressure; good stress case. |
| Performance strategy | Functional correctness first, then optimize | Keep architecture right for later tuning. |
| Reading mode | Continuous vertical scroll | Modern reading experience; matches viewport model. |
| License intent | Open source/internal use | MuPDF AGPL risk acceptable for MVP intent. |
| Architecture baseline | Option A: single-document worker + pixmap LRU | Respects MuPDF thread constraints; UI stays responsive. |

## 4. Architecture

### 4.1 Threading and Ownership

- **UI thread (eframe/egui)**: handles input, scroll/zoom state, viewport calculation, render request submission, result polling, texture upload/eviction, and painting. It does **not** call MuPDF render APIs.
- **Document worker thread (1 per open document)**: owns `mupdf::Document` and all derived MuPDF objects used for page load/render. All MuPDF calls are serialized on this thread.
- **Communication**: channels (`std::sync::mpsc` or `crossbeam-channel`).
  - Commands: `Open(path)`, `RenderPage { page_index, scale_bucket, request_id }`, `Close`
  - Results: `Opened { page_count, page_sizes_pt }`, `PageReady { page_index, scale_bucket, request_id, width, height, rgba }`, `PageFailed { page_index, scale_bucket, request_id, error }`, `Fatal { error }`

### 4.2 Open Path (Fast Open)

- `Open` performs only document open + page count + page size metadata collection.
- No full-page pre-render, no full-document preload.
- Page sizes are cached in UI `DocMeta` for stable layout/scrollbar calculation. For very large page counts, metadata loading can be optimized later; MVP uses straightforward metadata collection.

### 4.3 Module Boundaries

```text
pdf_light_reader/
├── Cargo.toml
├── build.rs                  # MuPDF static link / PDF-only config (later as needed)
└── src/
    ├── main.rs               # eframe entry
    ├── app.rs                # App state, input handling, frame update
    ├── ui/
    │   ├── mod.rs
    │   ├── viewport.rs       # visible page range calculation
    │   ├── scroll.rs         # continuous vertical layout
    │   └── widgets.rs        # toolbar/status controls
    ├── engine/
    │   ├── mod.rs
    │   ├── document.rs       # PdfDoc wrapper over mupdf-rs
    │   ├── page.rs           # page render helpers/types
    │   ├── pixmap.rs         # RGBA output value object
    │   └── error.rs          # EngineError
    ├── cache/
    │   ├── mod.rs
    │   └── lru_bitmap_cache.rs # byte-budget LRU for bitmaps/textures
    ├── task/
    │   ├── mod.rs
    │   ├── worker.rs         # document worker loop
    │   └── protocol.rs       # command/result/request key types
    └── util/
        ├── mod.rs
        └── platform.rs
```

Boundary rules:
- `engine`: MuPDF wrapper only; no UI, no cache policy.
- `cache`: eviction policy and resource release callbacks; no MuPDF rendering.
- `task`: background execution and message protocol; bridges UI and engine.
- `ui/app`: state and painting; no direct MuPDF object ownership.

MVP may omit `thumbnail_cache`, `search_task`, `mmap`, `sidebar` files until needed.

## 5. Viewport, Cache, and Scheduling

### 5.1 Continuous Vertical Layout

- `DocMeta` stores `page_sizes_pt`, computed `page_y_offsets_pt`, and `total_height_pt`.
- Render target size: `page_size_pt * zoom * pixels_per_point` (HiDPI-aware).
- Visible range is computed from `scroll_y` and viewport height.
- Prefetch buffer: `±2` pages around visible range, clamped to document bounds.
- Missing pages render placeholders with stable dimensions to avoid layout jumps.

### 5.2 Bitmap Cache

- **Key**: `(page_index: u32, scale_bucket: u32)`.
- **Scale bucket**: quantized zoom (e.g., 10% steps) to reduce cache churn.
- **Value**: RGBA pixel buffer metadata and optional uploaded egui texture handle.
- **Capacity**: byte-budget LRU with a configurable default (initial default: 256MB; tune during profiling). Eviction must drop pixel buffers and associated textures.
- **Page object cache**: deferred for MVP. Worker loads/renders/drops per request for simplicity and memory safety; add small page LRU only if profiling shows need.

### 5.3 Request Dedup and Staleness

- Maintain in-flight set keyed by render key.
- Do not resend in-flight keys.
- Discard stale results when key is no longer relevant (generation/request id check or current-want check).
- Priority: visible pages before prefetch pages. Fast scrolling should clear or deprioritize obsolete queued work.

### 5.4 Render Flow

```text
UI frame:
  want = visible_pages(scroll, zoom) + prefetch
  for key in want:
    if texture exists: draw
    else if bitmap exists: upload texture; draw
    else if not inflight: send RenderPage; mark inflight; draw placeholder

Worker:
  receive RenderPage
  load page -> render pixmap at scale -> copy RGBA -> drop pixmap/page
  send PageReady

UI on PageReady:
  if stale: drop
  else: insert bitmap cache; clear inflight; repaint
```

### 5.5 Zoom Behavior

- Zoom updates layout immediately.
- During/just after zoom, show stretched previous texture where available to avoid white flashes.
- Debounce new scale bucket requests (initially ~120ms).
- Clamp extreme scale to protect against huge pixmap allocation.

## 6. Engine and Error Handling

### 6.1 Engine Responsibilities

- Open PDF and expose page count/sizes.
- Render a page to RGBA8 at requested scale bucket.
- Convert MuPDF/internal errors into typed `Result` errors.

`PdfDoc`/MuPDF objects are worker-owned only. Cross-thread payloads are plain data (`Vec<u8>` RGBA + dimensions + ids).

### 6.2 Error Isolation

- **Open failure**: app enters `Error` state; no crash.
- **Page render failure**: mark that page as failed placeholder; other pages remain usable.
- **Worker panic/death**: catch task errors where possible; if worker exits unexpectedly, mark `WorkerDead` and allow reopen/close.
- **Corrupt PDF structures**: rely on MuPDF tolerance; never unwrap fatal paths in UI.

### 6.3 Resource Safety

- RAII/Drop-based cleanup for engine wrappers as needed; verify `mupdf-rs` ownership behavior before implementation.
- Enforce max pixel guard per render (max dimension or max total pixels).
- Ensure all temporary MuPDF objects are dropped before worker moves to next task.

## 7. UI Behavior

### 7.1 App States

- `Empty`: no document loaded, show Open button.
- `Opening { path }`: loading metadata.
- `Ready(DocView)`: scroll/zoom/render active.
- `Error { message }`: open/fatal error with recovery action.

### 7.2 MVP Controls

- Top bar: Open, current page / total, zoom out, zoom percentage, zoom in, Fit Width.
- Main area: continuous vertical pages with gaps and placeholders.
- Status feedback: opening/render errors, worker dead.

### 7.3 File Lifecycle

- Open via native dialog (`rfd`).
- Opening a new file closes old worker, clears caches/inflight/textures, starts new worker.
- On window close, send `Close`, join worker with timeout, release resources.

## 8. Testing and Acceptance

### 8.1 Automated Tests

- **Unit tests**:
  - Viewport visible range calculation and prefetch clamping.
  - Byte-budget LRU eviction and release callback behavior.
  - Scale bucket quantization.
  - Inflight dedup and stale result discard.
- **Engine integration tests** (with small PDF fixtures in `tests/fixtures/`):
  - Open document returns page count/sizes.
  - Render page returns valid RGBA dimensions.
  - Corrupt/bad page path returns error, no panic.

### 8.2 Manual Acceptance

- Large scanned PDF opens to responsive UI; first visible pages appear progressively.
- Fast scrolling does not crash or show stale page overwrite.
- Zooming keeps app responsive; old image stretches briefly, sharp image replaces it.
- Memory does not grow unbounded during long scrolling sessions (LRU cap effective).

### 8.3 MVP Acceptance Criteria

- Local PDF can be opened and page count displayed.
- Continuous vertical scroll works.
- Zoom controls work (wheel/+/-/fit-width).
- Cache has capacity limit and evicts/releases resources.
- Render/decode work happens off UI thread.
- Single page render failure does not crash document.
- Runs on macOS dev environment; structure is cross-platform ready.

## 9. Risks and Open Items

| Risk | Impact | Mitigation |
|---|---|---|
| MuPDF AGPL license | Distribution constraints | Open/internal MVP OK; revisit before public proprietary distribution. |
| `mupdf-rs` API/version differences | Implementation churn | Pin version early; isolate behind engine wrappers; verify RAII/thread behavior. |
| Huge pixmap on extreme zoom | OOM/crash risk | Max pixel guard; clamp zoom; bucket quantization. |
| HiDPI scaling errors | Blurry or oversized renders | Include `pixels_per_point` in render size calculation. |
| Worker queue backlog on fast scroll | Latency/memory spikes | Inflight dedup, stale drop, visible-first priority, queue pruning. |
| Missing fonts in text PDFs | Glyph fallback boxes | Low impact for scanned MVP; add system font fallback later. |

## 10. Implementation Handoff

After this spec is approved, create an implementation plan using the `writing-plans` skill. The plan should sequence work as: project scaffold + engine wrapper + worker protocol + viewport/layout + bitmap LRU + egui integration + tests/fixtures + manual acceptance checklist.
