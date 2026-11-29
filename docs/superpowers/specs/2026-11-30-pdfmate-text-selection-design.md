# PDFMate Text Selection and Copy Design

**Date:** 2026-11-30  
**Status:** Approved in brainstorming, pending spec review  
**Scope:** Text selection and plain-text copy for PDFMate

## Goal

Add cross-page text selection and copy to PDFMate while preserving the existing architecture: MuPDF operations run only on the worker thread, UI renders prepared bitmaps/data, and large PDFs remain responsive.

## Agreed Brief

- **Selection:** Drag character-level selection + double-click word selection + triple-click line selection. Selection can span multiple continuous pages.
- **Interaction:** Default text selection mode. Left-drag selects text; wheel/scrollbar/touchpad scroll.
- **Copy:** `Ctrl/Cmd+C` and right-click `Copy` menu copy plain text.
- **Out of MVP:** Shift+arrow keyboard selection, Select All, rich/formatted copy, OCR for scanned PDFs, Hand/Select tool toggle.

## Architecture

### Constraints

- MuPDF `Document/Page/TextPage` operations stay on the worker thread.
- UI receives plain DTOs and draws selection overlays over rendered page bitmaps.
- Text extraction is on-demand (no full-document eager extraction on open).
- Existing render/search/TOC/recent-restore behavior remains unchanged unless required for integration.

### Text DTOs

Add to `src/task/protocol.rs` (or a dedicated text DTO module; implementation may place in `src/engine/text.rs` and re-export):

```rust
#[derive(Debug, Clone)]
pub struct TextChar {
    pub bbox: (f32, f32, f32, f32), // page-space, axis-aligned, normalized min/max
    pub ch: String,                  // Unicode text for this char/glyph unit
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

`bbox` coordinates are page-space and normalized to min/max. `ch` is `String` to safely represent MuPDF character output. Empty/invalid boxes are skipped.

### Worker Commands and Events

Add to protocol:

```rust
Command::GetPageText { page_index: usize, request_id: u64 }

WorkerEvent::PageTextReady { request_id: u64, text: PageText }
WorkerEvent::PageTextFailed { request_id: u64, page_index: usize, message: String }
```

Worker behavior:
- `GetPageText` loads the page and creates a MuPDF `TextPage`, extracts blocks/lines/chars into `PageText`, and emits `PageTextReady`.
- Extraction runs as a normal command in the worker loop (not a long multi-page scan). It must not panic the worker; errors emit `PageTextFailed`.
- UI ignores stale `PageTextReady/Failed` when `request_id` does not match the latest request for that page or the document/view generation has changed.

## UI Selection Model

### State

Add to `DocView`:

```rust
struct TextPos {
    page: usize,
    block: usize,
    line: usize,
    char: usize,
}

struct SelectionState {
    anchor: TextPos,
    focus: TextPos,
    selecting: bool,
}
```

Fields:
- `selection: Option<SelectionState>`
- `text_cache: HashMap<usize, PageText>` (or small LRU wrapper; MVP cap 32 pages, evict least-recently-used pages not currently in selection range)
- `text_inflight: HashSet<usize>`
- `text_request_id: u64`

### Hit Testing

- Map screen point to page rect, then to page-space: `px = (screen_x - page_rect.left()) / zoom + bounds.x0`, `py = ...`.
- If page text not cached, send `GetPageText` and do not create a precise selection on this event (MVP).
- Find nearest char by bbox containment first, then nearest char center on nearest line, then line start/end fallback. Return `None` for pages with no text.

### Interaction Rules

- **Left press on text:** set anchor=focus to hit char, `selecting=true`, clear previous selection.
- **Drag:** update focus to hit char; request text for entered pages as needed. Selection range is lexical min/max of anchor/focus by `(page, block, line, char)`.
- **Release:** `selecting=false`.
- **Double click:** select word at hit char. Word boundary MVP rule: contiguous chars where `ch` is not Unicode whitespace and not Unicode punctuation/symbol separator boundary; implementation may use a simple `is_alphanumeric()`/underscore or Unicode category check, but must be deterministic and documented in code. If no word found, select the char.
- **Triple click:** select entire line.
- **Click empty/non-text area:** clear selection.
- **Scroll:** keeps selection.
- **Zoom:** selection remains logical page-space positions; highlights remap on draw.

## Cross-Page Selection and Copy

### Highlight

- For visible pages intersecting selection range, obtain cached `PageText`. Skip pages without cache.
- Compute selected char ranges per line and merge adjacent selected char rects on the same line into one screen rect for painting efficiency.
- Draw selection fill after bitmap; recommended layer order: bitmap -> search highlight -> selection highlight. Selection color: semi-transparent blue (e.g. `rgba(80,140,255,80)`).

### Copy

- Build plain text by iterating selected chars in reading order across pages/blocks/lines.
- Insert `\n` at line boundaries within selection. Insert `\n` between selected blocks/pages when appropriate (MVP: single `\n` between lines; no extra blank line).
- `Ctrl/Cmd+C`: if selection exists, `ctx.copy_text(text)`.
- Right-click context menu on selected area: show `Copy`; clicking copies selected text.
- If a selected page's text is missing, skip that page and log warning (MVP). 

## Error Handling and Edge Cases

- **No text layer / extraction failure:** no crash, no selection for that page; log warning.
- **Stale text events:** ignore mismatched `request_id` or old document state.
- **Doc switch/close:** clear selection, text cache, inflight, request id counter.
- **Large text pages:** cap text cache at 32 pages (LRU). Eviction must not evict pages currently intersecting selection if avoidable; if unavoidable, keep selection logical but skip highlight until reloaded.
- **Clipboard unavailable:** ignore copy failure gracefully (log).
- **Cross-page drag with missing intermediate text:** selection still spans logical page positions already known; missing pages render no highlight until text arrives.

## Testing

### Automated

- **Unit tests (app/logic):**
  - TextPos ordering and range contains/check for cross-page selection.
  - Word boundary selection and line selection helpers.
  - Plain-text assembly for single-page and cross-page ranges.
  - Screen->page->selection rect mapping with non-zero bounds origin.
  - Selection clear on document switch/empty click.
- **Worker/engine tests:**
  - `GetPageText` returns non-empty DTO for `tests/fixtures/search_text.pdf` (has text).
  - `GetPageText` failure/no-text path handled without panic.

### Manual Acceptance

Create `docs/manual-text-selection-acceptance.md` covering:
- Drag selection within a page highlights text and copies correctly.
- Double-click selects word; triple-click selects line.
- Cross-page drag selection highlights across pages and copies in reading order.
- `Ctrl/Cmd+C` copies selected text.
- Right-click on selection shows Copy and copies.
- Selection remains after scroll, remaps correctly after zoom.
- Click outside text clears selection.
- Switching documents clears selection/cache.
- Scanned/no-text PDF does not crash; selection unavailable.

## Risks / Notes

- **MuPDF TextPage API details:** `mupdf-rs 0.4.4` exposes `Page::to_text_page` and `TextPage::blocks()/search()`. Char iteration API must be confirmed during implementation; isolate extraction in engine/worker.
- **Performance:** text DTOs can be large; 32-page LRU cap bounds memory. Highlight merging reduces painter calls.
- **Cross-page UX:** missing text for intermediate pages may cause temporary gaps; acceptable for MVP with on-demand loading.
- **Clipboard:** use egui/eframe clipboard API (`ctx.copy_text`), verify on target platforms during manual acceptance.