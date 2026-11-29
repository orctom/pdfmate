# Manual Acceptance - Recent Files and Restore

## Recent Files
- [ ] Open several PDFs; Recent menu shows them in most-recent-first order
- [ ] Reopening an already-recent PDF moves it to top (no duplicate)
- [ ] Recent list caps at 10 entries
- [ ] Clicking a recent entry opens that PDF
- [ ] Missing recent entry is removed and shows a non-blocking status message
- [ ] "Remove missing" removes missing entries
- [ ] "Clear recent" empties the list

## Restore Reading State
- [ ] Open a PDF, scroll to a page/offset, change zoom
- [ ] Open another PDF, then reopen the first from Recent
- [ ] First PDF restores page/scroll position and zoom
- [ ] Restart app and open/reopen a recent PDF; reading state restores
- [ ] Corrupt `state.json` does not crash app; app starts with empty/default state

## Persistence
- [ ] State is saved on document switch and app exit
- [ ] State file is written atomically (`state.json.tmp` then rename)
- [ ] Missing parent config directory is created automatically
