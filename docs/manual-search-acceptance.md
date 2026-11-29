# Manual Acceptance - Search and Highlight

## Search Basics
- [ ] Open a PDF with selectable text; toolbar shows search input, Prev, Next, and status.
- [ ] Enter a query and press Enter; search starts and status shows Searching...
- [ ] First hit jumps to the matching page/location.
- [ ] Match count/status updates as results accumulate.

## Navigation
- [ ] `Next` moves to the next match and wraps around at end.
- [ ] `Prev` moves to the previous match and wraps around at start.
- [ ] Pressing Enter with same query and existing results jumps to next match.
- [ ] Pressing Enter with changed query starts a new search.

## Highlighting
- [ ] Current page shows highlights for all matches on that page.
- [ ] Current match is emphasized with a stronger color than other matches.
- [ ] Zoom in/out keeps highlight alignment with page text.
- [ ] Scrolling between pages shows highlights on pages with matches.

## Cancelation / State
- [ ] Starting a new query cancels/replaces old results (no stale old-query highlights).
- [ ] Switching to another document clears search state/highlights.
- [ ] Empty query clears search highlights and status.

## Edge Cases
- [ ] Query with no matches shows `No matches`.
- [ ] Query with >2000 matches shows truncated status and stops at cap.
- [ ] Scanned/image-only PDF does not crash; shows no false matches.
- [ ] Searching while scrolling/rendering does not deadlock UI.