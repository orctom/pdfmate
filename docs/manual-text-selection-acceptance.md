# Manual Text Selection and Copy Acceptance

## Setup
- Build and run: `cargo run`
- Open a text PDF (e.g. `tests/fixtures/search_text.pdf` or any multi-page text PDF).
- For no-text case, open a scanned/image-only PDF if available.

## Checklist

- [ ] **Drag selection:** Left-drag over text selects characters; selection highlight appears.
- [ ] **Double-click word:** Double-click selects a word.
- [ ] **Triple-click line:** Triple-click selects a full line.
- [ ] **Cross-page selection:** Drag from text on one page to another selects continuously across pages.
- [ ] **Ctrl/Cmd+C:** With selection, pressing Ctrl/Cmd+C copies plain text to clipboard; paste into another app confirms content.
- [ ] **Right-click Copy:** Right-click on document with active selection shows `Copy`; clicking it copies selected text.
- [ ] **Scroll persistence:** Scroll away and back; selection remains.
- [ ] **Zoom remap:** Change zoom; selection highlight stays aligned to selected text.
- [ ] **Clear selection:** Click empty/non-text area clears selection.
- [ ] **Document switch/close:** Opening another document or returning to empty state clears selection/text cache.
- [ ] **No-text page safety:** On scanned/no-text page, drag does not crash; selection unavailable gracefully.
- [ ] **Large PDF responsiveness:** Open large PDF; text selection requests do not freeze UI.