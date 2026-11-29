# Manual Print Acceptance

## Setup
- Run: `cargo run`
- Open a multi-page PDF with text and images.

## Checklist
- [ ] **Toolbar Print button:** visible; disabled when no document open; enabled when document open.
- [ ] **macOS:** Print opens system print dialog; Print to PDF or printer produces readable output; vector/text remains sharp.
- [ ] **Windows:** Print opens system print dialog; output is readable (high DPI raster fallback accepted for v1); no clipping/tiny pages.
- [ ] **Linux:** Print triggers supported backend; if unsupported, app shows clear backend-unavailable message; no crash.
- [ ] **Cancel:** cancelling dialog does not show error and does not break document viewing.
- [ ] **Failure:** invalid/unavailable backend shows readable status; app remains usable.
- [ ] **Large PDF:** initiating print does not crash/freeze the app.
