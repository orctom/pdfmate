# PDFMate Link Navigation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add internal and external PDF link navigation with click-to-activate/drag-to-select behavior in the default text-selection mode.

**Architecture:** Worker extracts page links into plain DTOs via `GetPageLinks`; UI caches link DTOs per page, performs hit testing in page-space, shows a pointing-hand cursor on hover, and disambiguates click vs drag. Internal links navigate to the resolved target page; external URIs open through the system handler.

**Tech Stack:** Rust, `mupdf-rs 0.4.4` (`Page::links()`), `egui/eframe`, `crossbeam-channel`, `open` crate for external URI opening.

**Spec:** `docs/superpowers/specs/2026-11-30-pdfmate-link-navigation-design.md`

## Global Constraints

- **MuPDF on worker only:** `Document/Page/LinkIter` operations run on worker thread; UI receives plain DTOs.
- **Interaction:** default text-selection mode remains; link hover shows pointing-hand cursor; click activates link, drag beyond threshold selects text.
- **Link scope:** internal PDF links jump within current document; external URIs (`http/https/mailto` and other explicit schemes) open via system handler directly, no confirmation.
- **No shell interpolation:** external URI opening must pass URI as argument/API, never shell-interpolated.
- **v1 destination:** internal navigation jumps to resolved target page; exact x/y/zoom not required.

## Review Focus

- **Click on link starts text selection instead of navigating** — click without drag should activate link; drag beyond threshold should select text.
- **External URI opened unsafely** — URI must be passed to system opener as argument, not shell command string.
- **Stale PageLinksReady after doc switch** — old links applied to new document; expect request_id/doc-state guard.
- **Link bounds mapped without page origin** — hit box offset on non-zero-origin pages; expect subtracting `bounds.x0/y0`.
- **Missing link cache blocks UI** — hover/click on uncached page should request links and degrade gracefully, not panic or freeze.

---

## File Structure

- Modify: `Cargo.toml` — add `open` crate dependency.
- Modify: `src/task/protocol.rs` — add `LinkAnnotation`, `GetPageLinks`, `PageLinksReady/PageLinksFailed`.
- Modify: `src/engine/doc.rs` — add `extract_page_links(page_index)`.
- Modify: `src/task/worker.rs` — handle `GetPageLinks`.
- Modify: `src/app.rs` — link cache, hit testing, pending-link/click-drag disambiguation, cursor, navigation/open.
- Create: `docs/manual-link-navigation-acceptance.md` — manual acceptance checklist.
- Test: `src/engine/doc.rs`, `src/task/worker.rs`, `src/app.rs`.

### Task 1: Link DTOs and Worker Extraction

**Files:**
- Modify: `src/task/protocol.rs`
- Modify: `src/engine/doc.rs`
- Modify: `src/task/worker.rs`
- Test: `src/task/worker.rs`

**Interfaces:**
- Produces: `LinkAnnotation { bounds_pt: (f32,f32,f32,f32), target_page: Option<usize>, uri: String }`.
- Produces: `Command::GetPageLinks { page_index, request_id }`.
- Produces: `WorkerEvent::PageLinksReady { request_id, page_index, links }`, `WorkerEvent::PageLinksFailed { request_id, page_index, message }`.
- Consumes: existing worker command loop.

- [ ] **Step 1: Write failing worker test for GetPageLinks**

Add to `src/task/worker.rs` tests. Use a PDF fixture that has links if present; otherwise create a simple assertion that command returns an empty/successful response for a page with no links. For robustness, use `tests/fixtures/search_text.pdf` and assert command completes with `PageLinksReady`:

```rust
#[test]
fn worker_get_page_links_returns_ready() {
    let worker = spawn_worker();
    worker
        .cmd_tx
        .send(Command::Open("tests/fixtures/search_text.pdf".into()))
        .unwrap();
    for _ in 0..200 {
        if let Ok(WorkerEvent::Opened { .. }) =
            worker.event_rx.recv_timeout(Duration::from_millis(50))
        {
            break;
        }
    }
    worker
        .cmd_tx
        .send(Command::GetPageLinks {
            page_index: 0,
            request_id: 11,
        })
        .unwrap();
    let mut got = false;
    for _ in 0..200 {
        if let Ok(WorkerEvent::PageLinksReady {
            request_id,
            page_index,
            links: _,
        }) = worker.event_rx.recv_timeout(Duration::from_millis(50))
        {
            if request_id == 11 && page_index == 0 {
                got = true;
                break;
            }
        }
    }
    assert!(got, "page links ready");
    let _ = worker.cmd_tx.send(Command::Close);
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test worker_get_page_links_returns_ready -- --nocapture`
Expected: FAIL because `GetPageLinks`/link DTOs do not exist.

- [ ] **Step 3: Implement DTOs, command/event, engine extraction, worker handling**

In `src/task/protocol.rs`, add:

```rust
#[derive(Debug, Clone)]
pub struct LinkAnnotation {
    pub bounds_pt: (f32, f32, f32, f32),
    pub target_page: Option<usize>,
    pub uri: String,
}
```

Add to `Command`:

```rust
GetPageLinks { page_index: usize, request_id: u64 },
```

Add to `WorkerEvent`:

```rust
PageLinksReady {
    request_id: u64,
    page_index: usize,
    links: Vec<LinkAnnotation>,
},
PageLinksFailed {
    request_id: u64,
    page_index: usize,
    message: String,
},
```

In `src/engine/doc.rs`, add:

```rust
pub fn extract_page_links(
    &self,
    index: usize,
) -> Result<Vec<crate::task::protocol::LinkAnnotation>, EngineError> {
    if index >= self.page_count {
        return Err(EngineError::PageOutOfRange {
            page: index,
            count: self.page_count,
        });
    }
    let page = self
        .doc
        .load_page(index as i32)
        .map_err(|e| EngineError::PageLoadFailed {
            page: index,
            message: e.to_string(),
        })?;
    let mut out = Vec::new();
    let links = page.links().map_err(|e| EngineError::RenderFailed {
        page: index,
        message: format!("links failed: {e}"),
    })?;
    for link in links {
        let b = link.bounds;
        let bounds_pt = (
            b.x0.min(b.x1),
            b.y0.min(b.y1),
            b.x0.max(b.x1),
            b.y0.max(b.y1),
        );
        if bounds_pt.2 <= bounds_pt.0 || bounds_pt.3 <= bounds_pt.1 {
            continue;
        }
        let target_page = {
            let p = link.page as usize;
            if p < self.page_count { Some(p) } else { None }
        };
        out.push(crate::task::protocol::LinkAnnotation {
            bounds_pt,
            target_page,
            uri: link.uri,
        });
    }
    Ok(out)
}
```

In `src/task/worker.rs` `handle_command`, add:

```rust
Command::GetPageLinks {
    page_index,
    request_id,
} => {
    let Some(doc) = doc.as_ref() else {
        let _ = event_tx.send(WorkerEvent::PageLinksFailed {
            request_id,
            page_index,
            message: "no document open".to_string(),
        });
        return LoopControl::Continue;
    };
    match doc.extract_page_links(page_index) {
        Ok(links) => {
            let _ = event_tx.send(WorkerEvent::PageLinksReady {
                request_id,
                page_index,
                links,
            });
        }
        Err(e) => {
            let _ = event_tx.send(WorkerEvent::PageLinksFailed {
                request_id,
                page_index,
                message: e.to_string(),
            });
        }
    }
    LoopControl::Continue
}
```

In `src/app.rs`, add temporary match arms in the worker event poll loop so the code compiles:

```rust
WorkerEvent::PageLinksReady { .. } => {}
WorkerEvent::PageLinksFailed { .. } => {}
```

Task 2 replaces these with stale-safe cache updates.

- [ ] **Step 4: Run test to verify pass**

Run: `cargo test worker_get_page_links_returns_ready -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/task/protocol.rs src/engine/doc.rs src/task/worker.rs src/app.rs
git commit -m "feat: add page link extraction"
```

### Task 2: Link Cache and Hit Testing Helpers

**Files:**
- Modify: `src/app.rs`
- Test: `src/app.rs`

**Interfaces:**
- Produces: `PendingLink` state and link cache fields on `DocView`.
- Produces: `hit_test_link(page_links, page_x, page_y) -> Option<usize>`.
- Produces: `request_page_links_if_needed(view, page_index)`.
- Consumes: `LinkAnnotation` DTO.

- [ ] **Step 1: Write failing tests for link hit testing and target classification**

Add to `src/app.rs` tests:

```rust
#[test]
fn hit_test_link_returns_index() {
    let links = vec![crate::task::protocol::LinkAnnotation {
        bounds_pt: (10.0, 10.0, 50.0, 20.0),
        target_page: Some(1),
        uri: "#page=2".into(),
    }];
    assert_eq!(hit_test_link(&links, 20.0, 15.0), Some(0));
    assert_eq!(hit_test_link(&links, 0.0, 0.0), None);
}

#[test]
fn classify_link_target_prefers_internal_page() {
    let link = crate::task::protocol::LinkAnnotation {
        bounds_pt: (0.0, 0.0, 1.0, 1.0),
        target_page: Some(2),
        uri: "https://example.com".into(),
    };
    assert_eq!(classify_link_target(&link), LinkTarget::InternalPage(2));
}
```

- [ ] **Step 2: Run test to verify fail**

Run: `cargo test hit_test_link_returns_index -- --nocapture`
Expected: FAIL missing helper/types.

- [ ] **Step 3: Implement helpers and DocView state**

Add to `src/app.rs`:

```rust
#[derive(Debug, Clone, Copy)]
struct PendingLink {
    page_index: usize,
    link_index: usize,
    press_pos: egui::Pos2,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LinkTarget {
    InternalPage(usize),
    ExternalUri(String),
    Unsupported,
}

fn hit_test_link(links: &[crate::task::protocol::LinkAnnotation], page_x: f32, page_y: f32) -> Option<usize> {
    links.iter().position(|l| {
        let (x0, y0, x1, y1) = l.bounds_pt;
        page_x >= x0 && page_x <= x1 && page_y >= y0 && page_y <= y1
    })
}

fn classify_link_target(link: &crate::task::protocol::LinkAnnotation) -> LinkTarget {
    if let Some(p) = link.target_page {
        return LinkTarget::InternalPage(p);
    }
    let uri = link.uri.trim();
    if uri.is_empty() {
        return LinkTarget::Unsupported;
    }
    if uri.contains(':') {
        return LinkTarget::ExternalUri(uri.to_string());
    }
    LinkTarget::Unsupported
}
```

Add fields to `DocView`:

```rust
link_cache: HashMap<usize, Vec<crate::task::protocol::LinkAnnotation>>,
link_inflight: HashSet<usize>,
link_request_id: u64,
pending_link: Option<PendingLink>,
```

Initialize/clear them on open/close/doc switch. Add `request_page_links_if_needed` similar to text request.

Handle `PageLinksReady/PageLinksFailed` in poll loop: if request_id matches current `link_request_id`, update cache/remove inflight and log failures.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test hit_test_link_returns_index classify_link_target_prefers_internal_page -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/app.rs
git commit -m "feat: add link cache and hit testing"
```

### Task 3: Click/Drag Disambiguation and Link Activation

**Files:**
- Modify: `Cargo.toml`
- Modify: `src/app.rs`
- Test: `src/app.rs`

**Interfaces:**
- Consumes: link cache, `PendingLink`, `classify_link_target`.
- Produces: pointer cursor on link hover, click activates link, drag cancels activation and selects text.

- [ ] **Step 1: Write failing tests for click/drag threshold and external target classification**

Add to `src/app.rs` tests:

```rust
#[test]
fn link_drag_threshold_cancels_activation() {
    let press = egui::pos2(10.0, 10.0);
    let release = egui::pos2(20.0, 10.0);
    assert!(should_cancel_link_click(press, release, 5.0));
    let near = egui::pos2(12.0, 11.0);
    assert!(!should_cancel_link_click(press, near, 5.0));
}

#[test]
fn classify_external_http_link() {
    let link = crate::task::protocol::LinkAnnotation {
        bounds_pt: (0.0, 0.0, 1.0, 1.0),
        target_page: None,
        uri: "https://example.com".into(),
    };
    assert_eq!(
        classify_link_target(&link),
        LinkTarget::ExternalUri("https://example.com".to_string())
    );
}
```

Add helper for testing:

```rust
fn should_cancel_link_click(press: egui::Pos2, release: egui::Pos2, threshold: f32) -> bool;
```

- [ ] **Step 2: Run test to verify fail**

Run: `cargo test link_drag_threshold_cancels_activation -- --nocapture`
Expected: FAIL missing helpers.

- [ ] **Step 3: Implement disambiguation and activation**

Add `open = "5"` to `Cargo.toml` dependencies (or implement platform command helper; prefer `open` crate for simplicity and no shell interpolation):

```toml
open = "5"
```

In `src/app.rs`, add helpers:

```rust
fn should_cancel_link_click(press: egui::Pos2, release: egui::Pos2, threshold: f32) -> bool {
    press.distance(release) > threshold
}
```

For opening external links:

```rust
fn open_external_uri(uri: &str) -> Result<(), String> {
    open::that_detached(uri).map_err(|e| e.to_string())
}
```

In `render_doc` pointer handling:
- compute `hovered_link` for current pointer pos using link cache; if hit, set `CursorIcon::PointingHand` and request links.
- on primary press: if link hit, set `pending_link`; also store anchor for possible text selection but do not clear pending until drag threshold exceeded.
- on drag: if pending_link exists and distance > 5px, clear pending_link and start text selection (set selection anchor/focus at press/drag pos as existing behavior expects).
- on release: if pending_link exists and not cancelled, activate link:
  - internal: `view.scroll_to_page = Some(p); view.pending_scroll_y = None;`
  - external: call `open_external_uri`; on error set status via returned Option (plumb through render_doc return or set on view - use `Option<String>` fatal is not right; add `view.status_message` mechanism or return a tuple; prefer `render_doc -> (Option<String>, Option<String>)` or set a field on DocView like `status_notice` and app copies it).
- keep existing text selection for non-link clicks/drags.

Plumb status notice cleanly by adding `status_notice: Option<String>` to `DocView` and in app update copy it to `self.status_message`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test link_drag_threshold_cancels_activation -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add Cargo.toml src/app.rs Cargo.lock
git commit -m "feat: activate PDF links with click drag disambiguation"
```

### Task 4: Manual Acceptance and Full Verification

**Files:**
- Create: `docs/manual-link-navigation-acceptance.md`
- Modify: verification fixes if needed

**Interfaces:**
- Consumes: completed link navigation feature.
- Produces: manual checklist and passing automated verification.

- [ ] **Step 1: Create manual acceptance checklist**

Create `docs/manual-link-navigation-acceptance.md`:

```markdown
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
```

- [ ] **Step 2: Run focused tests**

Run: `cargo test link -- --nocapture`
Expected: PASS.

- [ ] **Step 3: Run full verification**

Run: `cargo test`
Expected: PASS.

Run: `cargo fmt --check`
Expected: PASS.

Run: `cargo clippy --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add docs/manual-link-navigation-acceptance.md
# include any verification fixes
git commit -m "docs: add manual link navigation acceptance checklist"
```

If verification fixes were needed, commit them separately with `fix:` messages before this docs commit.
