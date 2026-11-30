# PDFMate Link Navigation Design

**Date:** 2026-11-30  
**Status:** Approved in brainstorming (sections 1-3), pending written-spec review  
**Scope:** Internal and external link navigation in PDFMate

## Goal

Allow users to activate PDF links in the document view: internal links jump within the current document, external URIs open through the system default handler. The feature coexists with the default text-selection interaction.

## Agreed Understanding

- **Link types:** v1 supports internal PDF links and external URI links. `http/https/mailto` and other explicit-scheme URIs open via system handler.
- **Internal target:** Jump to the resolved target page inside the current document. `mupdf-rs 0.4.4` exposes resolved page number but not exact destination x/y/zoom; v1 jumps to page.
- **Interaction:** Default text-selection mode remains. Hovering a link shows a pointing-hand cursor. Left click activates the link; dragging beyond threshold selects text instead.
- **External behavior:** External URIs open directly with no confirmation dialog (user confirmed).
- **Constraints:** MuPDF operations stay on worker thread; UI receives plain DTOs. No shell-interpolated URI opening.

## Architecture

### DTOs and Protocol

Add to `src/task/protocol.rs` (or a small link DTO module re-exported there):

```rust
#[derive(Debug, Clone)]
pub struct LinkAnnotation {
    pub bounds_pt: (f32, f32, f32, f32), // page-space, normalized min/max
    pub target_page: Option<usize>,      // internal resolved page within document
    pub uri: String,                     // original URI
}
```

Commands/events:

```rust
Command::GetPageLinks { page_index: usize, request_id: u64 }
WorkerEvent::PageLinksReady { request_id: u64, page_index: usize, links: Vec<LinkAnnotation> }
WorkerEvent::PageLinksFailed { request_id: u64, page_index: usize, message: String }
```

### Worker Extraction

- Worker handles `GetPageLinks` by loading the page and iterating `page.links()`.
- For each link, normalize bounds to min/max. Convert `page` (u32) to `usize` when in range; set `target_page=None` for out-of-range or external links.
- Keep `uri` as-is. Do not open links on worker.
- Emit `PageLinksReady`/`PageLinksFailed`; no panics across worker boundary.

### UI Cache and State

`DocView` adds:

- `link_cache: HashMap<usize, Vec<LinkAnnotation>>`
- `link_inflight: HashSet<usize>`
- `link_request_id: u64`
- `pending_link: Option<PendingLink>` where `PendingLink { page_index, link_index, press_pos }`

Links are requested on demand for visible/hovered/clicked pages. Stale `request_id` results are ignored. Cache is cleared on document switch/close.

## Interaction Design

### Hit Testing

- Map screen point to page-space: `(screen - page_rect.min) / zoom + bounds_origin`.
- A link is hit when the page-space point is inside `bounds_pt`.
- If page links are not cached, request them; hover/click may miss until cache arrives (MVP).

### Click/Drag Disambiguation

- **Primary press on link hit:** record `pending_link`; do not activate immediately.
- **Drag beyond threshold (5px):** clear `pending_link` and proceed with existing text-selection drag behavior.
- **Primary release without exceeding threshold:** if pending link is still valid and release is on same link, activate it.
- **Press not on link:** existing text selection behavior unchanged.

Cursor: when hovering a link hit, set `CursorIcon::PointingHand`.

### Activation

- **Internal:** if `target_page` is `Some`, navigate via existing scroll mechanism (`scroll_to_page`/`pending_scroll_y`) and clear pending state.
- **External:** if URI has explicit supported scheme (`http`, `https`, `mailto`, or other non-empty scheme per implementation decision) and no internal target is used, open with system handler. v1 opens directly, no confirmation.
- **Invalid/unsupported:** show status message, no panic.

External opening must pass URI as argument to platform opener; no shell string interpolation.

## Error Handling

- Stale/failed link fetch: log and ignore; do not break rendering/selection.
- Invalid target page: fall back to external URI if present, else status message.
- External open failure: `status_message` with readable error.
- Empty URI: ignore.
- Doc switch/close: clear link cache, inflight, pending.

## Testing

### Automated

- Unit tests for page-space link hit testing including non-zero bounds origin.
- Unit tests for click/drag threshold disambiguation.
- Unit tests for URI/target classification (internal page, external scheme, empty/unsupported).
- Unit tests for stale request ignoring.
- Worker/engine test for link extraction using a fixture PDF containing links, or a generated minimal test fixture.

### Manual Acceptance

Create `docs/manual-link-navigation-acceptance.md` covering:

- Internal link click jumps to target page.
- External http/https/mailto link opens in system handler.
- Hover over link shows pointing-hand cursor.
- Press-drag on link selects text and does not navigate.
- Click on link activates navigation.
- Missing/cached-late links do not crash.
- Document switch clears link state.

## Out of Scope (v1)

- Exact destination x/y/zoom navigation.
- Visual link highlight/underline overlay.
- JavaScript/Launch/file/complex actions.
- External-link confirmation dialog.
- Link editing/annotation creation.