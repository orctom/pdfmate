# PDFMate Print Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a Print action that opens the OS native print dialog for the currently opened PDF, with vector/text fidelity preferred and cross-platform v1 support.

**Architecture:** Add a small `print` module with a platform-dispatched `print_document(PrintRequest)` API and typed `PrintError`. The UI wires a toolbar Print button to the current Ready document path; platform backends handle native dialog/printing. macOS uses PDFKit/AppKit via objc2 to show the native print dialog. Windows uses Win32 print dialog + GDI with MuPDF high-DPI raster fallback (accepted). Linux v1 uses CUPS `lp`/`lpr` command submission as a best-effort backend and returns clear `BackendUnavailable` when no supported command exists; desktop-native dialog parity is a known Linux risk tracked in manual acceptance.

**Tech Stack:** Rust, `eframe/egui`, `mupdf-rs 0.4.4`, platform crates (`objc2` family on macOS, `windows` crate on Windows), `std::process::Command` for Linux fallbacks, existing app/toolbar modules.

**Spec:** `docs/superpowers/specs/2026-11-30-pdfmate-print-design.md`

## Global Constraints

- **System native print dialog:** v1 uses OS/system print dialog; no custom app-side range dialog.
- **Platform coverage:** v1 targets Windows + macOS + Linux.
- **Fidelity:** Prefer original PDF/vector fidelity. Windows v1 accepts explicit high-DPI raster fallback.
- **No UI-thread MuPDF objects:** MuPDF operations remain off UI thread except not applicable here; printing backend must not corrupt app state. Any heavy rendering/prep should be isolated.
- **Cancellation is normal:** user cancel is not an error status.
- **No panic across backend boundary:** backend failures map to `PrintError`/readable status.

## Review Focus

- **Missing/invalid document path** when Print clicked — should be disabled or show clear message, never panic.
- **User cancels native dialog** — should not show error or corrupt document state.
- **Linux environment without supported print dialog/backend** — should return clear `BackendUnavailable`, not silent failure.
- **Windows raster fallback quality/scale** — printed output must be readable; page sizing/DPI mapping must not clip or tiny-print.
- **Main-thread dialog invocation** — backend called in UI action path; implementation must avoid deadlocking eframe event loop or blocking worker protocol.

---

## File Structure

- Create: `src/print/mod.rs` — `PrintRequest`, `PrintError`, user-message mapping, `print_document` dispatch.
- Create: `src/print/macos.rs` — macOS native print dialog backend.
- Create: `src/print/windows.rs` — Windows print dialog + raster fallback backend.
- Create: `src/print/linux.rs` — Linux print backend / capability check.
- Modify: `src/lib.rs` — export `print` module.
- Modify: `src/ui/toolbar.rs` — add Print button/action.
- Modify: `src/app.rs` — wire Print action, status/error handling.
- Create: `docs/manual-print-acceptance.md` — manual platform acceptance checklist.
- Modify: `Cargo.toml` — platform dependencies.

### Task 1: Print Types and Error Mapping

**Files:**
- Create: `src/print/mod.rs`
- Modify: `src/lib.rs`
- Test: `src/print/mod.rs`

**Interfaces:**
- Produces: `PrintRequest { path: PathBuf, current_page: usize, page_count: usize }`.
- Produces: `PrintError::{UnsupportedPlatform, BackendUnavailable, DialogFailed, Cancelled}`.
- Produces: `print_document(req: &PrintRequest) -> Result<(), PrintError>`.
- Produces: `PrintError::user_message(&self) -> String`.
- Consumes: nothing.

- [ ] **Step 1: Write failing unit tests for error mapping**

Add to `src/print/mod.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn cancelled_has_no_error_message() {
        assert_eq!(PrintError::Cancelled.user_message(), "");
    }

    #[test]
    fn backend_unavailable_message_is_readable() {
        let msg = PrintError::BackendUnavailable("cups missing".into()).user_message();
        assert!(msg.contains("cups missing"));
    }

    #[test]
    fn request_holds_document_info() {
        let req = PrintRequest {
            path: PathBuf::from("/tmp/a.pdf"),
            current_page: 2,
            page_count: 10,
        };
        assert_eq!(req.current_page, 2);
        assert_eq!(req.page_count, 10);
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test print:: -- --nocapture`
Expected: FAIL because `print` module/types do not exist.

- [ ] **Step 3: Implement minimal print module**

Create `src/print/mod.rs`:

```rust
use std::path::PathBuf;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "linux")]
mod linux;

#[derive(Debug, Clone)]
pub struct PrintRequest {
    pub path: PathBuf,
    pub current_page: usize,
    pub page_count: usize,
}

#[derive(Debug, Clone)]
pub enum PrintError {
    UnsupportedPlatform(String),
    BackendUnavailable(String),
    DialogFailed(String),
    Cancelled,
}

impl PrintError {
    pub fn user_message(&self) -> String {
        match self {
            PrintError::Cancelled => String::new(),
            PrintError::UnsupportedPlatform(msg) => format!("Printing unsupported: {msg}"),
            PrintError::BackendUnavailable(msg) => format!("Printing unavailable: {msg}"),
            PrintError::DialogFailed(msg) => format!("Print failed: {msg}"),
        }
    }
}

pub fn print_document(req: &PrintRequest) -> Result<(), PrintError> {
    if !req.path.exists() {
        return Err(PrintError::DialogFailed(format!(
            "file not found: {}",
            req.path.display()
        )));
    }
    #[cfg(target_os = "macos")]
    {
        return macos::print_document(req);
    }
    #[cfg(target_os = "windows")]
    {
        return windows::print_document(req);
    }
    #[cfg(target_os = "linux")]
    {
        return linux::print_document(req);
    }
    #[allow(unreachable_code)]
    Err(PrintError::UnsupportedPlatform(
        std::env::consts::OS.to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn cancelled_has_no_error_message() {
        assert_eq!(PrintError::Cancelled.user_message(), "");
    }

    #[test]
    fn backend_unavailable_message_is_readable() {
        let msg = PrintError::BackendUnavailable("cups missing".into()).user_message();
        assert!(msg.contains("cups missing"));
    }

    #[test]
    fn request_holds_document_info() {
        let req = PrintRequest {
            path: PathBuf::from("/tmp/a.pdf"),
            current_page: 2,
            page_count: 10,
        };
        assert_eq!(req.current_page, 2);
        assert_eq!(req.page_count, 10);
    }
}
```

Create placeholder platform files with the same signature returning `UnsupportedPlatform`/`BackendUnavailable` so module compiles on all targets:

`src/print/macos.rs`:
```rust
use super::{PrintError, PrintRequest};

pub fn print_document(_req: &PrintRequest) -> Result<(), PrintError> {
    Err(PrintError::BackendUnavailable(
        "macOS print backend not implemented".to_string(),
    ))
}
```

`src/print/windows.rs`:
```rust
use super::{PrintError, PrintRequest};

pub fn print_document(_req: &PrintRequest) -> Result<(), PrintError> {
    Err(PrintError::BackendUnavailable(
        "Windows print backend not implemented".to_string(),
    ))
}
```

`src/print/linux.rs`:
```rust
use super::{PrintError, PrintRequest};

pub fn print_document(_req: &PrintRequest) -> Result<(), PrintError> {
    Err(PrintError::BackendUnavailable(
        "Linux print backend not implemented".to_string(),
    ))
}
```

Add to `src/lib.rs`:

```rust
pub mod print;
```

- [ ] **Step 4: Run test to verify pass**

Run: `cargo test print:: -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/print/mod.rs src/print/macos.rs src/print/windows.rs src/print/linux.rs src/lib.rs
git commit -m "feat: add print module scaffold"
```

### Task 2: Toolbar and App Print Wiring

**Files:**
- Modify: `src/ui/toolbar.rs`
- Modify: `src/app.rs`
- Test: `src/app.rs` (unit tests for request/status mapping as feasible)

**Interfaces:**
- Consumes: `crate::print::{print_document, PrintRequest, PrintError}`.
- Produces: `ToolbarAction.print: bool`.
- Produces: app status message on cancel/failure; no state corruption.

- [ ] **Step 1: Write failing test for print error status mapping**

Add to `src/app.rs` tests:

```rust
#[test]
fn print_error_cancelled_is_silent() {
    let msg = print_status_message(Err(crate::print::PrintError::Cancelled));
    assert_eq!(msg, None);
}

#[test]
fn print_error_failure_is_reported() {
    let msg = print_status_message(Err(crate::print::PrintError::DialogFailed("boom".into())));
    assert!(msg.unwrap().contains("boom"));
}
```

- [ ] **Step 2: Run test to verify fail**

Run: `cargo test print_error_cancelled_is_silent -- --nocapture`
Expected: FAIL with missing `print_status_message`.

- [ ] **Step 3: Implement toolbar and app wiring**

In `src/ui/toolbar.rs`, add field to `ToolbarAction`:

```rust
pub print: bool,
```

Initialize it `false` in `show_toolbar`. Add button near Open/Recent or before separator:

```rust
if ui.add_enabled(page_info.is_some(), egui::Button::new("Print")).clicked() {
    action.print = true;
}
```

In `src/app.rs`, add helper:

```rust
fn print_status_message(result: Result<(), crate::print::PrintError>) -> Option<String> {
    match result {
        Ok(()) => Some("Print dialog opened".to_string()),
        Err(crate::print::PrintError::Cancelled) => None,
        Err(e) => Some(e.user_message()),
    }
}
```

In `update`, read `action.print` and handle:

```rust
if print_clicked {
    if let AppState::Ready(view) = &self.state {
        let req = crate::print::PrintRequest {
            path: view.path.clone(),
            current_page: view.current_page,
            page_count: view.page_count,
        };
        self.status_message = print_status_message(crate::print::print_document(&req));
    }
}
```

Add `let mut print_clicked = false;` and set from toolbar action. Do not change document state on print.

- [ ] **Step 4: Run test to verify pass**

Run: `cargo test print_error_cancelled_is_silent print_error_failure_is_reported -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/ui/toolbar.rs src/app.rs
git commit -m "feat: wire print action in toolbar"
```

### Task 3: macOS Print Backend

**Files:**
- Modify: `Cargo.toml`
- Modify: `src/print/macos.rs`
- Test: `src/print/macos.rs` (cfg-gated compile/unit helpers where possible)

**Interfaces:**
- Consumes: `PrintRequest`.
- Produces: native print dialog via macOS PDFKit/AppKit, or `PrintError`.

- [ ] **Step 1: Add macOS dependencies**

In `Cargo.toml`, add target-specific deps:

```toml
[target.'cfg(target_os = "macos")'.dependencies]
objc2 = "0.6"
objc2-foundation = { version = "0.3", features = ["NSString", "NSURL"] }
objc2-app-kit = { version = "0.3", features = ["NSPrintInfo", "NSPrintOperation", "NSRunningApplication"] }
objc2-pdf-kit = { version = "0.3", features = ["PDFDocument"] }
```

If exact feature names differ for the selected crate versions, adjust to the minimum compiling feature set; do not add unused crates.

- [ ] **Step 2: Write failing/compiling smoke test or helper test**

Add in `src/print/macos.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn missing_file_maps_to_dialog_failed() {
        let req = PrintRequest {
            path: PathBuf::from("/nope/missing.pdf"),
            current_page: 0,
            page_count: 1,
        };
        let err = print_document(&req).unwrap_err();
        matches!(err, PrintError::DialogFailed(_));
    }
}
```

Note: native dialog cannot be automated; keep tests to non-dialog logic.

- [ ] **Step 3: Implement macOS backend**

Implement `src/print/macos.rs` using PDFKit:

```rust
use super::{PrintError, PrintRequest};
use objc2_foundation::{NSString, NSURL};
use objc2_pdf_kit::PDFDocument;

pub fn print_document(req: &PrintRequest) -> Result<(), PrintError> {
    if !req.path.exists() {
        return Err(PrintError::DialogFailed(format!(
            "file not found: {}",
            req.path.display()
        )));
    }
    let path = req
        .path
        .to_str()
        .ok_or_else(|| PrintError::DialogFailed("invalid path encoding".to_string()))?;
    let ns_path = NSString::from_str(path);
    let url = NSURL::fileURLWithPath(&ns_path);
    let doc = unsafe { PDFDocument::initWithURL(PDFDocument::alloc(), &url) }
        .ok_or_else(|| PrintError::DialogFailed("failed to load PDF for printing".to_string()))?;
    let op = unsafe { doc.printOperationForPrintInfo_scalingMode_autoRotate(None, 1, true) }
        .ok_or_else(|| PrintError::DialogFailed("failed to create print operation".to_string()))?;
    unsafe {
        op.setShowsPrintPanel(true);
        op.setShowsProgressPanel(true);
    }
    let ok = unsafe { op.runOperation() };
    if ok {
        Ok(())
    } else {
        Err(PrintError::Cancelled)
    }
}
```

Adjust to actual objc2 0.6/0.3 API names if needed; the implementation must compile on macOS and preserve behavior: show native dialog, cancel maps to `Cancelled`.

- [ ] **Step 4: Run tests**

Run: `cargo test print:: -- --nocapture`
Expected: PASS on host; macOS-specific behavior manually verified.

- [ ] **Step 5: Commit**

```bash
git add Cargo.toml src/print/macos.rs
git commit -m "feat: add macOS print backend"
```

### Task 4: Windows Print Backend (High-DPI Raster Fallback)

**Files:**
- Modify: `Cargo.toml`
- Modify: `src/print/windows.rs`
- Test: `src/print/windows.rs` (non-dialog helpers)

**Interfaces:**
- Consumes: `PrintRequest`.
- Produces: Windows print dialog + printed pages via GDI, high-DPI raster fallback.

- [ ] **Step 1: Add Windows dependencies**

In `Cargo.toml`:

```toml
[target.'cfg(target_os = "windows")'.dependencies]
windows = { version = "0.58", features = [
  "Win32_Foundation",
  "Win32_Graphics_Gdi",
  "Win32_Graphics_Printing",
  "Win32_UI_Controls_Dialogs",
  "Win32_UI_WindowsAndMessaging",
] }
```

Use minimal feature set that compiles.

- [ ] **Step 2: Write failing helper tests for page sizing**

Add pure helper in `windows.rs`:

```rust
fn fit_rect(src_w: i32, src_h: i32, dst_w: i32, dst_h: i32) -> (i32, i32, i32, i32) {
    let src_ratio = src_w as f64 / src_h.max(1) as f64;
    let dst_ratio = dst_w as f64 / dst_h.max(1) as f64;
    let (w, h) = if src_ratio > dst_ratio {
        (dst_w, (dst_w as f64 / src_ratio).round() as i32)
    } else {
        (((dst_h as f64) * src_ratio).round() as i32, dst_h)
    };
    let x = (dst_w - w) / 2;
    let y = (dst_h - h) / 2;
    (x, y, w.max(1), h.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fit_rect_centers_wide_image() {
        let (x, y, w, h) = fit_rect(200, 100, 100, 100);
        assert_eq!(x, 0);
        assert_eq!(w, 100);
        assert!(y >= 0);
        assert!(h <= 100);
    }
}
```

Run test first to confirm failure before adding helper.

- [ ] **Step 3: Implement Windows backend**

Implement `print_document` to:
- Validate path exists.
- Show Win32 `PRINTDLGEXW`/`PrintDlgEx` (or `PRINTDLGW`) to get printer DC. Cancel => `PrintError::Cancelled`.
- For each page, render via MuPDF at high DPI (e.g. 300 DPI => scale = 300/72) to RGBA, convert to DIB, `StartDocW`/`StartPage`/`StretchDIBits`/`EndPage`/`EndDoc`.
- Clean up DC/handles in all paths.
- Map errors to `PrintError::DialogFailed`.

Keep this backend self-contained; do not reuse UI MuPDF document objects. Open document in backend as needed for rendering.

- [ ] **Step 4: Run tests**

Run: `cargo test print:: -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add Cargo.toml src/print/windows.rs
git commit -m "feat: add Windows raster print backend"
```

### Task 5: Linux Print Backend

**Files:**
- Modify: `src/print/linux.rs`
- Test: `src/print/linux.rs`

**Interfaces:**
- Consumes: `PrintRequest`.
- Produces: print submission via available desktop print command or clear `BackendUnavailable`.

- [ ] **Step 1: Write failing tests for command selection helper**

Add pure helper:

```rust
fn select_print_command(has_lp: bool, has_lpr: bool) -> Option<&'static str> {
    if has_lp { Some("lp") } else if has_lpr { Some("lpr") } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prefers_lp() {
        assert_eq!(select_print_command(true, true), Some("lp"));
    }
    #[test]
    fn none_when_missing() {
        assert_eq!(select_print_command(false, false), None);
    }
}
```

- [ ] **Step 2: Run test to verify fail**

Run: `cargo test print::linux -- --nocapture`
Expected: FAIL until helper exists.

- [ ] **Step 3: Implement Linux backend**

Implement `print_document`:
- Validate path.
- Detect commands with `std::process::Command::new("sh").arg("-c").arg("command -v lp")` or equivalent `which` check.
- If `lp` exists, run `lp <file>` as a minimal v1 submission path; document that native dialog availability depends on desktop environment/integration. If command exits non-zero, return `DialogFailed` with stderr.
- If no supported command, return `BackendUnavailable("no supported print command found (lp/lpr); install CUPS")`.
- Keep implementation explicit and safe; no shell interpolation of untrusted args beyond passing path as argument.

```rust
use super::{PrintError, PrintRequest};
use std::process::Command;

fn command_exists(cmd: &str) -> bool {
    Command::new("sh")
        .arg("-lc")
        .arg(format!("command -v {cmd} >/dev/null 2>&1"))
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn select_print_command(has_lp: bool, has_lpr: bool) -> Option<&'static str> {
    if has_lp {
        Some("lp")
    } else if has_lpr {
        Some("lpr")
    } else {
        None
    }
}

pub fn print_document(req: &PrintRequest) -> Result<(), PrintError> {
    if !req.path.exists() {
        return Err(PrintError::DialogFailed(format!(
            "file not found: {}",
            req.path.display()
        )));
    }
    let has_lp = command_exists("lp");
    let has_lpr = command_exists("lpr");
    let cmd = select_print_command(has_lp, has_lpr).ok_or_else(|| {
        PrintError::BackendUnavailable(
            "no supported print command found (lp/lpr); install CUPS".to_string(),
        )
    })?;
    let output = Command::new(cmd)
        .arg(&req.path)
        .output()
        .map_err(|e| PrintError::DialogFailed(format!("failed to run {cmd}: {e}")))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(PrintError::DialogFailed(format!("{cmd} failed: {stderr}")))
    }
}
```

Note in code comment: this is a best-effort Linux backend; full native dialog parity may require desktop-specific integration and is tracked by manual acceptance/risk.

- [ ] **Step 4: Run tests**

Run: `cargo test print::linux -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/print/linux.rs
git commit -m "feat: add Linux print backend"
```

### Task 6: Manual Acceptance and Full Verification

**Files:**
- Create: `docs/manual-print-acceptance.md`
- Modify: files as needed for verification fixes

**Interfaces:**
- Consumes: completed print feature.
- Produces: manual checklist and passing automated verification.

- [ ] **Step 1: Create manual acceptance checklist**

Create `docs/manual-print-acceptance.md`:

```markdown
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
```

- [ ] **Step 2: Run focused tests**

Run: `cargo test print -- --nocapture`
Expected: PASS.

- [ ] **Step 3: Run full verification**

Run: `cargo test`
Expected: PASS.

Run: `cargo fmt --check`
Expected: PASS (run `cargo fmt` if needed).

Run: `cargo clippy --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add docs/manual-print-acceptance.md
# include any verification fixes
git commit -m "docs: add manual print acceptance checklist"
```

If verification fixes were needed, commit them separately with `fix:` messages before this docs commit.
