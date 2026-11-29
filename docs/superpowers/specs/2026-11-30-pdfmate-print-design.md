# PDFMate Print Design

**Date:** 2026-11-30  
**Status:** Approved in brainstorming (sections 1-4), pending written-spec review  
**Scope:** Add system-native printing to PDFMate

## Goal

Allow users to print the currently opened PDF from PDFMate using the operating system's native print dialog, with vector/text fidelity preferred and cross-platform support for Windows, macOS, and Linux.

## Agreed Understanding

- **Outcome:** Clicking Print opens the OS native print dialog and sends the document to a physical printer or Print to PDF.
- **Scope:** Users can print current page, entire document, or page range through the capabilities provided by the system print dialog/platform. v1 does not implement a custom app-side range dialog.
- **Platforms:** v1 targets Windows + macOS + Linux.
- **Fidelity:** Prefer original PDF/vector fidelity. User accepted a Windows v1 fallback to high-DPI rasterized output when a reliable vector path is not available; this fallback must be explicit in implementation notes/docs.
- **Constraints:** Existing stack is `eframe/egui + mupdf-rs`; no print code exists; `mupdf-rs 0.4` has no print API. Native print integration is platform-specific.

## Architecture

### Flow

1. **UI trigger:** Toolbar adds a `Print` button. Enabled only when a document is open and has a valid path.
2. **Request build:** App builds a `PrintRequest` containing the open PDF path, current page index, and page count.
3. **Platform dispatch:** `pdfmate::print::print_document(&req)` dispatches by `cfg(target_os)` to a platform backend.
4. **Native dialog:** Backend opens the system print dialog on the main thread. The full PDF document is provided as the print source; page range/copies/printer selection are handled by the OS dialog where supported.
5. **Feedback:** Cancellation is non-error. Success/failure is reported through status messaging without corrupting document state.

### Threading

- Native print dialogs generally require main-thread execution; backends run on the UI/main thread when invoked from the app action.
- Heavy preparation (if any temp PDF/raster preparation is introduced) should be isolated so UI remains responsive. v1 keeps the path simple and avoids blocking state corruption.

## Modules and Interfaces

### New Files

- `src/print/mod.rs` - public types, error mapping, platform dispatch.
- `src/print/macos.rs` - macOS backend (`#[cfg(target_os = "macos")]`).
- `src/print/windows.rs` - Windows backend (`#[cfg(target_os = "windows")]`).
- `src/print/linux.rs` - Linux backend (`#[cfg(target_os = "linux")]`).
- `docs/manual-print-acceptance.md` - manual GUI/platform acceptance checklist.

### Modified Files

- `src/ui/toolbar.rs` - add Print button and `ToolbarAction.print`.
- `src/app.rs` - wire print action, validate Ready state/path, call print backend, surface status/errors.
- `src/lib.rs` or module wiring as needed - expose `print` module.
- `Cargo.toml` - add platform-specific dependencies required by selected backends.

### Interface Sketch

```rust
pub struct PrintRequest {
    pub path: std::path::PathBuf,
    pub current_page: usize, // 0-based, best-effort hint
    pub page_count: usize,
}

pub enum PrintError {
    UnsupportedPlatform(String),
    BackendUnavailable(String),
    DialogFailed(String),
    Cancelled,
}

pub fn print_document(req: &PrintRequest) -> Result<(), PrintError>;
```

`PrintError` must implement user-readable display/mapping; `Cancelled` is not shown as failure.

## Platform Backend Strategy

| Platform | v1 primary path | Fidelity | Risk / fallback |
|---|---|---|---|
| macOS | PDFKit/AppKit native print operation (`NSPrintOperation`/PDFKit print operation) showing system print dialog | Vector/text preferred | Requires objc2/PDFKit bindings; must run on main thread. |
| Windows | Win32 print dialog + GDI printer DC; MuPDF renders pages at high DPI for printing | High-DPI raster fallback (accepted) | Reliable vector PDF printing is complex; v1 prioritizes reliable system-dialog printing. Vector path is a follow-up. |
| Linux | CUPS/desktop print backend submitting PDF, preferring native/dialog-capable integration where available | PDF/vector preferred | Desktop/dialog fragmentation; missing dependencies return `BackendUnavailable` with clear message. |

### Platform Notes

- **macOS:** Prefer passing PDF data/path through PDFKit print operation so system dialog handles printer/range/copies.
- **Windows:** Use system print dialog; render selected/all pages as high-quality raster images to printer context. Document the fidelity tradeoff.
- **Linux:** Prefer a path that shows a native/desktop print dialog and submits PDF. If unavailable, fail clearly with actionable backend/dependency error; do not silently no-op.

## Error Handling

- **No document / invalid path:** Print disabled or returns a clear status message.
- **Backend unavailable:** Readable error naming missing platform dependency/capability.
- **User cancelled:** No error state; optional status message.
- **Dialog/print failure:** Show readable message; app remains usable.
- **Temp/resource cleanup:** Any temp files/resources cleaned up on success/failure.

## Testing

### Automated

- Unit tests for request validation/building from Ready app state.
- Unit tests for `PrintError` user-message mapping.
- Unit tests for any pure helpers (page range normalization/scaling calculations) introduced by implementation.
- `cfg`-gated compilation of platform modules where practical.

### Manual Acceptance

Create `docs/manual-print-acceptance.md` covering:

- macOS: Print button opens system print dialog; printing all/current/range via dialog works or Print to PDF works.
- Windows: Print button opens system print dialog; output is readable at high DPI; range/all/current via dialog works where supported.
- Linux: Print button opens native/desktop print dialog or reports clear backend-unavailable error; PDF/vector submission works in supported environments.
- Cancel does not crash or corrupt app state.
- No document means Print disabled.
- Large document: opening print flow does not freeze/crash app.

## Out of Scope (v1)

- Custom in-app print preview/layout editor.
- Advanced margin/scaling/composition controls beyond what OS dialog provides.
- Batch printing multiple documents.
- Persisting per-printer advanced settings.
- Guaranteed identical page-range UX across all OS print dialogs/drivers.

## Risks

- **Cross-platform native integration complexity:** highest risk; isolate per OS and keep interfaces small.
- **Windows vector fidelity gap:** explicitly accepted v1 raster fallback; track as follow-up.
- **Linux environment fragmentation:** may require runtime capability checks and clear unsupported/dependency errors.
- **Main-thread dialog behavior:** backend API must be compatible with eframe/winit event loop constraints.
