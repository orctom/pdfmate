# PdfMate TOC Sidebar Design Spec

> Date: 2026-11-29  
> Status: Draft for review  
> Scope: MVP+1 TOC sidebar (no thumbnails)

## 1. Summary

Add a Table of Contents (TOC/outline) sidebar to PdfMate. The sidebar shows the PDF outline as a tree, supports collapse/expand, mouse-resizable width, click-to-jump navigation, and active-item highlighting based on the current visible page. TOC extraction runs in the document worker; the UI renders plain DTO data only.

## 2. Goals and Non-Goals

### Goals

- Collapsible left sidebar for TOC.
- Mouse-resizable sidebar width (with sensible min/max).
- Tree view with multi-level expand/collapse.
- Click TOC item to jump to target page.
- Highlight active TOC item by current visible page (nearest preceding item with page index).
- Graceful handling when PDF has no outline or an item target cannot be resolved.

### Non-Goals

- Thumbnails.
- TOC text search/filter.
- Editing bookmarks.
- Exact intra-page y-offset destination jump (MVP jumps to page top).
- Outline virtualization for extremely large TOCs.

## 3. Confirmed Decisions

| Decision | Choice | Rationale |
|---|---|---|
| Feature | TOC only, no thumbnails | User pivoted from thumbnail request. |
| Interaction scope | Collapsible, tree, click jump, current-page highlight, resizable width | User-selected enhanced scope. |
| Highlight rule | Follow current visible page | Keeps navigation context while scrolling. |
| Architecture | Worker extracts outline DTO + UI tree render | Preserves MuPDF thread constraint and existing app architecture. |

## 4. Architecture

### 4.1 Data Model

```rust
pub struct TocNode {
    pub id: u32,                   // stable preorder id
    pub title: String,
    pub page_index: Option<usize>, // resolved 0-based page index
    pub children: Vec<TocNode>,
}
```

- `TocNode` is plain data owned by UI state; no MuPDF types cross thread boundary.
- `page_index == None` means the item is visible but not jumpable in MVP.

### 4.2 Worker Extraction

- On document open, worker extracts outline after metadata/page sizes (or as part of open flow) and emits it in `WorkerEvent::Opened { ..., toc: Vec<TocNode> }`.
- Destination resolution happens in worker. MVP resolves targets that map to a page index; unsupported destinations degrade to `page_index: None`.
- Extraction/resolve errors for individual nodes are tolerated; extraction failure for whole outline results in empty TOC and warning log, not document open failure.

### 4.3 UI State

`DocView` adds:

- `toc: Vec<TocNode>`
- `toc_visible: bool`
- `toc_expanded: HashSet<u32>`
- `toc_active_id: Option<u32>` (derived each frame or cached)

Sidebar width may be managed by egui panel state; if stored explicitly, clamp to min/max.

## 5. UI Behavior

### 5.1 Sidebar

- Left `SidePanel`, resizable by mouse drag.
- Suggested width bounds: min 180px, max 480px, default ~260px.
- Toolbar adds `TOC` toggle button. When hidden, central document view uses full width.
- Empty outline: show "No outline" placeholder.

### 5.2 Tree Rendering

- Render nodes recursively. Nodes with children use collapsible headers; leaf nodes use selectable/clickable rows.
- Default expansion: first level expanded.
- Clicking row toggles expansion when appropriate; clicking jump target navigates if `page_index` exists.

### 5.3 Jump and Highlight

- Jump: clicking a node with `page_index` scrolls document to that page top at current zoom.
- Active highlight: find last TOC entry in document order whose `page_index <= current_page`. Highlight that entry.
- Highlight updates as user scrolls; recomputation uses pure function over flattened TOC entries.

## 6. Testing and Acceptance

### 6.1 Automated Tests

- Pure logic tests:
  - active TOC item selection for current page (before/inside/after ranges, no jumpable entries).
  - flatten/preorder traversal helper if introduced.
  - empty/None-page-index handling.
- Worker/engine integration (if MuPDF outline API available in pinned version):
  - PDF with outline returns nodes.
  - PDF without outline returns empty vec.
  - outline extraction failure does not fail document open.

### 6.2 Manual Acceptance

- TOC toggle shows/hides sidebar.
- Sidebar width can be resized by mouse drag.
- Multi-level tree expands/collapses.
- Clicking TOC item jumps to target page.
- Scrolling document updates active TOC highlight.
- No-outline PDF shows empty state; reading/rendering unaffected.

## 7. Risks and Open Items

| Risk | Impact | Mitigation |
|---|---|---|
| mupdf-rs 0.4.x outline API shape differs | Implementation churn | Isolate extraction behind engine/worker helper; verify API first. |
| Destination types not resolvable | Some TOC items not jumpable | Degrade to `page_index: None`, keep visible. |
| Exact y offset not supported | Jump lands at page top only | Accept for MVP; document limitation. |
| Very large outlines | UI slowdown | Unusual; defer virtualization. |

## 8. Implementation Handoff

After spec approval, create an implementation plan with `writing-plans`. Suggested sequence: TOC DTO/protocol + worker extraction + active-item pure logic tests + sidebar UI/tree + jump/scroll + highlight + manual acceptance.
