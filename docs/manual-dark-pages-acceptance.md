# Manual Dark Pages Acceptance

## Setup
- Run: `cargo run`
- Open a PDF with white background and mixed content (text, images/charts if possible).

## Checklist
- [ ] **Dark theme default:** in Dark mode, PDF pages are darkened (white background becomes dark, text readable).
- [ ] **Light theme default:** in Light mode, PDF pages render normally.
- [ ] **System theme:** System mode follows effective OS theme for default dark-page behavior.
- [ ] **Toggle:** `View > Darken PDF Pages` toggles effective state and updates visible pages.
- [ ] **Override persistence:** manual override persists after app restart.
- [ ] **No re-open required:** toggling updates cached pages without reopening document.
- [ ] **Images/charts:** colored content remains reasonably recognizable (smart invert expectation, not perfect).
