# Manual Theme Acceptance

## Setup
- Run: `cargo run`
- Open any PDF (optional, theme applies app-wide).

## Checklist
- [ ] **Menu:** `View > Theme` shows `System`, `Light`, `Dark` with current selection checked.
- [ ] **Default:** on fresh state, theme defaults to System.
- [ ] **Switch Light:** selecting Light immediately applies light visuals.
- [ ] **Switch Dark:** selecting Dark immediately applies dark visuals.
- [ ] **Switch System:** selecting System follows OS theme (change OS theme to verify if possible).
- [ ] **Persistence:** selected theme persists after restarting the app.
- [ ] **Old state:** existing `state.json` without `theme` field loads with System default (no crash).
