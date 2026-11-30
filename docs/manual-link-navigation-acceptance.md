# Manual Link Navigation Acceptance

## Setup
- Run: `cargo run`
- Open a PDF containing internal links (TOC page or hyperlinks) and external links (http/https/mailto).

## Checklist
- [ ] **Internal link:** clicking an internal link jumps to the target page.
- [ ] **External link:** clicking http/https/mailto opens the system handler.
- [ ] **Hover cursor:** hovering a link shows pointing-hand cursor.
- [ ] **Drag selects text:** pressing on a link and dragging selects text; no navigation occurs.
- [ ] **Click activates:** quick click on link activates navigation/open.
- [ ] **Non-link behavior:** clicking/dragging non-link text still selects text as before.
- [ ] **Missing links:** pages without links behave normally; no crash.
- [ ] **Doc switch:** switching/closing documents clears link state.
- [ ] **Multiple inflight pages:** hovering across several linked pages before responses arrive does not wedge link navigation.
- [ ] **Unsupported scheme:** clicking a `file:` or other unsupported-scheme link shows an unsupported-link status, no crash.
