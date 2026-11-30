# Manual Document Properties Acceptance

## Setup
- Run: `cargo run`
- Open a PDF with known metadata (Title/Author/etc. if available).

## Checklist
- [ ] **Menu entry:** `File > Properties...` is enabled only when a document is open.
- [ ] **Shortcut:** `Cmd/Ctrl+I` opens the Document Properties modal when a document is open.
- [ ] **Modal:** dialog appears centered, shows title "Document Properties", and can be closed via Close button, window X, or Esc.
- [ ] **Fields:** shows Title, Author, Subject, Keywords, Creator, Producer, Created, Modified, Format, Encryption, Pages, File path, File size.
- [ ] **Empty values:** missing metadata fields display `-`.
- [ ] **File info:** page count, file path, and file size match the opened document.
- [ ] **No doc state:** with no document open, Properties is disabled and shortcut does not open modal.
- [ ] **Doc switch:** opening another document does not show stale properties from previous document.
