# PDFMate Search + Highlight Design

**Date:** 2026-11-29  
**Status:** Approved in brainstorming, pending spec review  
**Scope:** In-document text search and match highlighting for PDFMate

## Goal

Add in-document search and highlighting to PDFMate while preserving the existing architecture: MuPDF operations run only on the worker thread, the UI renders prepared bitmaps/data, and large PDFs remain responsive.

## Agreed Brief

- **UX:** Toolbar-inline search bar with query input, Prev/Next buttons, and match/status display.
- **Trigger:** Search executes only on Enter/click search action. Enter defaults to Next: if query is unchanged and results exist, move to next match; if query changed or no results, start a new search and jump to first match.
- **Behavior:** Background full-document search. First hit jumps immediately; remaining matches accumulate. New search cancels old search. Match cap: **2000**; when reached, stop scanning and report truncated.
- **Highlight:** Highlight all matches on the current page; emphasize the current match with a stronger color. Highlights follow zoom/scroll/page changes.
- **Out of MVP:** Case/whole-word toggles, search results side panel, cross-document search, OCR for scanned PDFs.

## Architecture

### Constraints

- `mupdf::Document/Page/Pixmap` and search operations stay on the worker thread.
- UI receives plain DTOs and draws overlays on top of rendered page bitmaps.
- Existing render/cache/TOC behavior remains unchanged unless required for search integration.

### Protocol

Add to `src/task/protocol.rs`:

```rust
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SearchRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

pub enum Command {
    // existing...
    SearchStart { search_id: u64, query: String },
    SearchCancel { search_id: u64 },
}

pub enum WorkerEvent {
    // existing...
    SearchStarted { search_id: u64, query: String, page_count: usize },
    SearchPageResult { search_id: u64, page_index: usize, matches: Vec<SearchRect> },
    SearchFinished { search_id: u64, total_matches: usize, truncated: bool },
    SearchCancelled { search_id: u64 },
    SearchFailed { search_id: u64, message: String },
}
```

`SearchRect` coordinates are PDF page-space axis-aligned rectangles normalized to min/max. MuPDF search quads/rects must be converted on the worker; implementation must verify the `mupdf-rs 0.4` API shape.

### Worker Execution Model

The worker remains single-threaded and owns the open `PdfDoc`. To support cancelation and first-hit feedback without blocking command handling for long periods, search runs as **incremental scan state** inside the worker loop:

- Worker state: `active_search: Option<ActiveSearch>` where `ActiveSearch { search_id, query, next_page, total_matches, truncated }`.
- On `SearchStart`: if a search is active, mark it cancelled (emit `SearchCancelled` for old id if appropriate) and replace with new active search; emit `SearchStarted`.
- Main loop behavior:
  - Process incoming commands with `try_recv`/`recv_timeout` as needed.
  - If an active search exists and no higher-priority control command preempts it, scan **one page per iteration**.
  - After each scanned page, emit `SearchPageResult` if matches found (or optionally emit empty only internally; not required).
  - Check commands between pages. If `SearchStart`/`SearchCancel`/`Close` arrives, cancel/replace/stop search before continuing.
  - `Render` commands received while searching are handled by the normal command path; the loop should prioritize command handling over scanning next page so rendering remains responsive. Concretely: drain/process available commands, then scan at most one search page when idle.
- When total matches reach 2000, stop scan and emit `SearchFinished { truncated: true, ... }`.
- When scan reaches page_count, emit `SearchFinished { truncated: false, ... }`.
- On `Close`, clear doc and active search; no search events required except optional cancellation not necessary for UI if UI clears state.

This keeps MuPDF access single-threaded while making search cancelable and responsive.

## Data Flow

1. User enters query and presses Enter/clicks Next.
2. UI validates query (empty => clear search). If new search needed, UI increments `search_id`, clears old matches, sets status Running, sends `Command::SearchStart`.
3. Worker emits `SearchStarted`, then `SearchPageResult` per page with matches. UI ignores events whose `search_id` does not match current.
4. UI appends matches in global order `(page_index asc, match_index asc)`. On first match, set `current_match` and scroll to that page/match.
5. Worker emits `SearchFinished` or `SearchCancelled`/`SearchFailed`. UI updates status/count.

## UI Design

### Toolbar

Extend `src/ui/toolbar.rs` with search controls:

- Search input (`TextEdit::singleline`, hint `Search`).
- Prev/Next buttons.
- Status text: `Searching...`, `No matches`, `3/12`, `12 matches`, `Truncated (2000)`, or failure.

`ToolbarAction` gains search-related fields, e.g. `search_submit: bool`, `search_prev: bool`, `search_next: bool`, `search_query_changed: Option<String>` or explicit query value. The exact shape is implementation detail; behavior must match the agreed UX.

### Search State

Add to `DocView` (or dedicated struct owned by app ready state):

```rust
search_input: String,
active_query: Option<String>,
search_id: u64,
search_status: SearchStatus,
total_matches: usize,
truncated: bool,
matches_by_page: HashMap<usize, Vec<SearchRect>>,
global_matches: Vec<(usize, usize)>, // (page_index, index within page)
current_match: Option<usize>, // index into global_matches
```

`SearchStatus`: `Idle | Running | Done | Cancelled | Failed(String)`.

### Navigation

- **Next/Prev** move `current_match` cyclically over `global_matches`.
- When `current_match` changes, set `scroll_to_page` and/or `pending_scroll_y` so the match is visible.
- Enter with same active query and existing results behaves as Next.
- Enter with changed query starts new search.

### Highlight Rendering

In `render_doc`, after drawing page bitmap for a visible page:

- Look up `matches_by_page[page_index]`.
- Draw each match as semi-transparent filled rect. Normal match: light yellow, low alpha. Current match: stronger orange/amber alpha.
- Draw overlays in screen coordinates after image painter call so they appear above the page.

### Coordinate Mapping

Search rects are in PDF page coordinates. Current rendering uses page size `(w,h) = bounds.x1-x0, bounds.y1-y0` but does not retain bounds origin. To handle non-zero origin pages correctly:

- Extend opened page metadata to include `page_bounds_pt: Vec<(f32, f32, f32, f32)>` (`x0,y0,x1,y1`) in protocol/DocView.
- Map page-space rect to screen:

```rust
sx0 = page_rect.left() + (x0 - bounds.x0) * zoom;
sy0 = page_rect.top()  + (y0 - bounds.y0) * zoom;
sx1 = page_rect.left() + (x1 - bounds.x0) * zoom;
sy1 = page_rect.top()  + (y1 - bounds.y0) * zoom;
```

- Normalize to min/max and clamp to page rect for safety.

## Error Handling and Edge Cases

- **Empty query:** clear search state/highlights, no worker command.
- **No matches:** `SearchFinished` with total 0; show "No matches".
- **Truncated:** stop at 2000 matches, show truncated status.
- **Stale events:** ignore any search event with `search_id != current search_id`.
- **Page search failure:** log and skip page; continue scanning. MVP does not surface per-page failure except logs.
- **Scanned/no text layer:** no matches, treated as normal no-match result.
- **Worker disconnect/fatal:** existing error path; clear/ignore search state.
- **Doc switch/close:** clear search UI state; send `SearchCancel` best-effort.

## Testing

### Automated

- **Pure logic tests:**
  - Search state reducer/helper: stale id ignored, reset on new query, cap/truncation, current match index movement.
  - Next/Prev wraparound over global matches.
  - Coordinate mapping with non-zero bounds origin.
- **Worker/protocol tests:**
  - `SearchStart` emits started/results/finished for a text PDF fixture.
  - `SearchCancel`/new search cancels old scan.
  - Search beyond cap returns truncated.
  - Search while renders requested does not deadlock (per interleaving strategy).
- **UI smoke/manual-oriented logic where practical:** toolbar action/state transitions.

Implementation should verify the `mupdf-rs 0.4` text search API before finalizing worker code; if API differs, adapt DTO mapping but keep protocol/UI behavior unchanged.

### Manual Acceptance

Add `docs/manual-search-acceptance.md` covering:

- Enter starts search; Next/Prev navigate matches; Enter on same query goes next.
- First hit jumps immediately on large/medium doc.
- Current page shows all match highlights; current match emphasized.
- Zoom/scroll keeps highlight alignment.
- New query cancels old search; switching docs clears search.
- 2000+ match query shows truncated status.
- No-match query shows "No matches".
- Scanned/image-only PDF shows no crash and no false matches.

## Risks / Notes

- **MuPDF API uncertainty:** `mupdf-rs 0.4` search method name/return type must be confirmed during implementation. Keep worker mapping isolated in `PdfDoc`/engine.
- **Performance:** Full-doc search is O(pages) in worker; cap limits memory. Per-page incremental scan keeps UI responsive.
- **Coordinate correctness:** Non-zero page origin is handled by storing page bounds; tests must cover it.
- **No OCR:** Scanned PDFs may legitimately return no matches; this is expected for MVP.
