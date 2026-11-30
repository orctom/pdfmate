# Manual Tabs Acceptance

## Setup
- Run: `cargo run`
- Have 2-3 local PDF files available.

## Checklist
- [ ] **Single tab visible:** opening one file shows tab bar with that file.
- [ ] **Multiple tabs:** opening multiple files creates multiple tabs.
- [ ] **Switch:** clicking tabs switches documents.
- [ ] **Close button:** closing tab removes it; closing active selects adjacent tab.
- [ ] **Cmd/Ctrl+W:** closes active tab; last close shows empty state.
- [ ] **Duplicate open:** opening already-open file activates existing tab (no duplicate).
- [ ] **Drag reorder:** tabs can be reordered; order persists after restart.
- [ ] **Session restore:** restart restores tab set, order, and active tab.
- [ ] **Lazy restore:** non-active restored tabs load on first activation.
- [ ] **Per-tab state:** scroll/zoom/search/selection remain per tab when switching.
- [ ] **Error isolation:** missing/bad restored tab shows error without breaking others.
