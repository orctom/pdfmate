# PdfMate Recent Files & Reading Position Restore Design Spec

> Date: 2026-11-29  
> Status: Draft for review  
> Scope: P2 - recent files + reading position restore

## 1. Summary

Add recent-file tracking and per-file reading position restore. PdfMate will persist recent opened PDFs and restore `page_index`, `scroll_y`, and `zoom` when reopening the same file. State is stored in a local JSON file in the platform config directory.

## 2. Goals and Non-Goals

### Goals

- Track recently opened PDFs (max 10), deduplicated, most-recent-first.
- Toolbar/entry UI to open recent files and clear recent list.
- Restore reading position on reopen: `page_index`, `scroll_y`, `zoom`.
- Persist state across app restarts in JSON config file.
- Tolerate corrupt/missing state and missing files without crashing.

### Non-Goals

- Restore TOC/sidebar/UI layout state.
- Cloud sync.
- File fingerprinting for moved/renamed files.
- Crash-safe periodic autosave beyond normal save points (acceptable MVP limitation).

## 3. Confirmed Decisions

| Decision | Choice | Rationale |
|---|---|---|
| Restore scope | page_index + scroll_y + zoom | Common reading experience, manageable complexity. |
| Recent UI | Toolbar/menu entry + 10 recent items | Simple and visible; no welcome page needed. |
| Persistence | JSON state file in config dir | Simple, debuggable, sufficient for MVP. |

## 4. Data Model and Persistence

### 4.1 State File

- Path: `<config_dir>/pdfmate/state.json` via `dirs::config_dir()`.
- Versioned JSON:

```json
{
  "version": 1,
  "recent_files": [
    { "path": "/abs/path/a.pdf", "opened_at_unix_ms": 1760000000000 }
  ],
  "reading_states": {
    "/abs/path/a.pdf": { "page_index": 12, "scroll_y": 3400.0, "zoom": 1.25 }
  }
}
```

### 4.2 Rules

- **Recent files**: max 10, most recent first, dedupe by path key.
- **Path key**: canonicalized absolute path when possible; fallback to absolute path.
- **Save points**: before opening/switching to another document; on app close/exit; after successful open update recent list.
- **Atomic write**: write temp file then rename.
- **Corrupt state**: log warning and start with empty state.
- **Restore clamp**: `page_index < page_count`, `zoom` within app min/max, `scroll_y >= 0`.

## 5. UI and Flow

### 5.1 Recent Files UI

- Toolbar gets `Recent` button/menu.
- Menu shows up to 10 recent entries (filename; full path as tooltip/secondary text).
- Clicking entry opens file. If missing, show non-fatal message and remove entry.
- `Clear Recent` action clears recent list (optionally keeps reading states; MVP may clear recent only).

### 5.2 Restore Flow

1. User opens file (dialog or recent).
2. If another document is open, capture and save its reading state.
3. Load document via worker.
4. On `Opened`, construct `DocView`; lookup reading state by path key.
5. Apply clamped zoom/page; apply scroll_y after initial layout/scroll area is ready.
6. Update recent files and persist state.

### 5.3 State Capture

- `page_index` from `view.current_page`.
- `zoom` from `view.zoom`.
- `scroll_y` from latest scroll offset tracked during render.

## 6. Testing and Acceptance

### 6.1 Automated Tests

- Recent list dedupe, cap 10, order, clear.
- State JSON roundtrip and corrupt JSON fallback.
- Restore clamp behavior.
- Tempdir save/load and atomic write behavior.
- Missing recent file removal logic.

### 6.2 Manual Acceptance

- Open several PDFs; Recent shows up to 10.
- Reopen a PDF after app restart; restores page/scroll/zoom.
- Missing recent file is handled gracefully.
- Clear Recent works.
- Corrupt state file does not crash app.

## 7. Risks and Open Items

| Risk | Impact | Mitigation |
|---|---|---|
| scroll_y restore timing | Wrong position on restore | Apply after first layout/frame with known content height. |
| Path moved/renamed | State not matched | MVP accepts path-key limitation. |
| Crash loses last state | Recent position slightly stale | Accept for MVP; consider periodic save later. |
| Config dir unwritable | State not persisted | Log warning, continue without persistence. |

## 8. Implementation Handoff

After spec approval, create implementation plan with `writing-plans`. Suggested sequence: state model + serde + persistence module + recent list logic tests + app wiring save/load hooks + Recent UI + restore-on-open + manual acceptance.
