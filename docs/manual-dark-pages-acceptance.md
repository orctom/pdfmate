# Manual Dark Pages Acceptance

## Setup
- Run: `cargo run`
- Open a PDF with white background and mixed content (text, images/charts if possible).

## Checklist
- [ ] **Dark theme:** in Dark mode, PDF pages are darkened automatically (no toggle).
- [ ] **Dark gray background:** white PDF background appears dark gray (not pure black), text remains readable.
- [ ] **Light theme:** in Light mode, PDF pages render normally.
- [ ] **System theme:** System mode follows effective OS theme for dark-page behavior.
- [ ] **Images/charts:** colored content remains reasonably recognizable (smart invert expectation, not perfect).
