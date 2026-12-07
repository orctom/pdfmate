use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui::{
    self, Color32, ColorImage, IdSalt, Pos2, Rect, Sense, Stroke, TextureHandle, TextureOptions,
    Vec2,
};

use crate::cache::bitmap_lru::BitmapLruCache;
use crate::state::{
    clamp_reading_state, default_state_path, load_state, normalize_path_key, save_state,
    AppStateData, ReadingState, ThemePreference,
};
use crate::task::protocol::{Command, RenderKey, WorkerEvent};
use crate::task::worker::{spawn_worker, WorkerHandle};
use crate::ui::icons::{self, Icon};
use crate::ui::scroll::{page_y_offsets, total_height};
use crate::ui::toolbar::show_bottom_bar;
use crate::ui::viewport::visible_page_range;

const PAGE_GAP_PT: f32 = 12.0;
const PREFETCH_PAGES: usize = 2;
const DEFAULT_CACHE_BYTES: usize = 512 * 1024 * 1024;
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 5.0;
const ZOOM_STEP: f32 = 0.1;
const ZOOM_DEBOUNCE_MS: u64 = 120;
const MAX_INFLIGHT_RENDERS: usize = 3;
const MAX_TEXTURE_UPLOADS_PER_FRAME: usize = 2;

struct Tab {
    id: u64,
    path: PathBuf,
    state: TabState,
}

enum TabState {
    Pending,
    Opening {
        worker: WorkerHandle,
    },
    PasswordPrompt {
        worker: WorkerHandle,
        path: PathBuf,
        input: String,
        was_wrong: bool,
    },
    Ready(Box<DocView>),
    Error {
        message: String,
    },
}

fn tab_path_key(path: &Path) -> String {
    normalize_path_key(path)
}

/// Format a path for "recent files" display: show the full path when it fits
/// within `max_chars`, otherwise elide leading directory components until it
/// fits, prefixing with `…/`. The full file name is always preserved when the
/// budget allows it.
/// The Id under which `ScrollArea::id_salt(salt)` persists its `State` in egui 0.38.
///
/// `ScrollArea::begin` calls `ui.make_persistent_id(id_salt)` where `id_salt: IdSalt`
/// is already hashed once, so `make_persistent_id` hashes it a second time. Reading
/// the state from outside must double-hash the salt the same way, otherwise we would
/// address a foreign id and observe offset 0.
fn scroll_area_state_id<T>(ui: &egui::Ui, salt: T) -> egui::Id
where
    T: core::hash::Hash + core::fmt::Debug + Copy,
{
    ui.scope_id().with_salt(IdSalt::new(IdSalt::new(salt)))
}

pub(crate) fn display_recent_path(path: &str, max_chars: usize) -> String {
    let char_count = path.chars().count();
    if char_count <= max_chars {
        return path.to_string();
    }
    let sep = std::path::MAIN_SEPARATOR;
    let parts: Vec<&str> = path.split(sep).filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return path.to_string();
    }
    let file_name = parts.last().copied().unwrap_or(path);
    let min_tail = format!("…{sep}{file_name}");
    if min_tail.chars().count() > max_chars || parts.len() <= 1 {
        return min_tail;
    }
    let mut start = 1usize;
    while start < parts.len().saturating_sub(1) {
        let candidate = format!("…{sep}{}", parts[start..].join(&sep.to_string()));
        if candidate.chars().count() <= max_chars {
            return candidate;
        }
        start += 1;
    }
    min_tail
}

fn find_tab_by_path(tabs: &[Tab], path: &Path) -> Option<u64> {
    let key = tab_path_key(path);
    tabs.iter()
        .find(|t| tab_path_key(&t.path) == key)
        .map(|t| t.id)
}

fn open_or_activate_tab(
    tabs: &mut Vec<Tab>,
    next_tab_id: &mut u64,
    path: PathBuf,
    _active_tab_id: Option<u64>,
) -> (Option<u64>, bool) {
    if let Some(id) = find_tab_by_path(tabs, &path) {
        return (Some(id), false);
    }
    let id = *next_tab_id;
    *next_tab_id += 1;
    tabs.push(Tab {
        id,
        path,
        state: TabState::Pending,
    });
    (Some(id), true)
}

#[allow(dead_code)]
fn close_tab_by_id(tabs: &mut Vec<Tab>, active_tab_id: &mut Option<u64>, tab_id: u64) {
    let Some(idx) = tabs.iter().position(|t| t.id == tab_id) else {
        return;
    };
    tabs.remove(idx);
    if *active_tab_id == Some(tab_id) {
        *active_tab_id = tabs
            .get(idx)
            .or_else(|| idx.checked_sub(1).and_then(|i| tabs.get(i)))
            .map(|t| t.id);
    }
}

#[allow(dead_code)]
fn dedupe_paths(paths: &[String]) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for p in paths {
        let pb = PathBuf::from(p);
        let key = tab_path_key(&pb);
        if seen.insert(key) {
            out.push(pb);
        }
    }
    out
}

fn restored_tabs(paths: &[String], active_path: Option<&str>) -> (Vec<Tab>, Option<usize>) {
    let mut tabs = Vec::new();
    for (next_id, p) in (1u64..).zip(dedupe_paths(paths)) {
        tabs.push(Tab {
            id: next_id,
            path: p,
            state: TabState::Pending,
        });
    }
    let active_idx = active_path
        .and_then(|ap| {
            let key = tab_path_key(Path::new(ap));
            tabs.iter().position(|t| tab_path_key(&t.path) == key)
        })
        .or_else(|| {
            if tabs.is_empty() {
                None
            } else {
                Some(tabs.len() - 1)
            }
        });
    (tabs, active_idx)
}

fn tab_title(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| path.display().to_string())
}

struct CachedBitmap {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    texture: Option<TextureHandle>,
}

#[derive(Debug, Clone)]
enum SearchStatus {
    Idle,
    Running,
    Done,
    Cancelled,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct TextPos {
    page: usize,
    block: usize,
    line: usize,
    char: usize,
}

#[derive(Debug, Clone)]
struct SelectionState {
    anchor: TextPos,
    focus: TextPos,
    selecting: bool,
}

fn ordered_text_pos(a: TextPos, b: TextPos) -> (TextPos, TextPos) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

fn selection_text(
    pages: &HashMap<usize, crate::task::protocol::PageText>,
    anchor: TextPos,
    focus: TextPos,
) -> String {
    let (start, end) = ordered_text_pos(anchor, focus);
    let mut out = String::new();
    let mut page_indices: Vec<usize> = pages.keys().copied().collect();
    page_indices.sort_unstable();
    for page_index in page_indices {
        if page_index < start.page || page_index > end.page {
            continue;
        }
        let Some(page) = pages.get(&page_index) else {
            continue;
        };
        for (bi, block) in page.blocks.iter().enumerate() {
            for (li, line) in block.lines.iter().enumerate() {
                let line_start = TextPos {
                    page: page_index,
                    block: bi,
                    line: li,
                    char: 0,
                };
                let line_end = TextPos {
                    page: page_index,
                    block: bi,
                    line: li,
                    char: line.chars.len(),
                };
                if line_end <= start || line_start > end {
                    continue;
                }
                let s = if page_index == start.page && bi == start.block && li == start.line {
                    start.char.min(line.chars.len())
                } else {
                    0
                };
                let e = if page_index == end.page && bi == end.block && li == end.line {
                    end.char.min(line.chars.len())
                } else {
                    line.chars.len()
                };
                if s < e {
                    if !out.is_empty() && !out.ends_with('\n') {
                        out.push('\n');
                    }
                    for ch in &line.chars[s..e] {
                        out.push_str(&ch.ch);
                    }
                }
            }
        }
    }
    out
}

fn is_word_char(ch: &str) -> bool {
    ch.chars().all(|c| c.is_alphanumeric() || c == '_')
}

fn select_word_at(
    page: &crate::task::protocol::PageText,
    pos: TextPos,
) -> Option<(TextPos, TextPos)> {
    let line = page.blocks.get(pos.block)?.lines.get(pos.line)?;
    if line.chars.is_empty() {
        return None;
    }
    let idx = pos.char.min(line.chars.len().saturating_sub(1));
    if !is_word_char(&line.chars[idx].ch) {
        return Some((
            TextPos {
                char: idx,
                ..pos.clone()
            },
            TextPos {
                char: idx + 1,
                ..pos
            },
        ));
    }
    let mut start = idx;
    let mut end = idx + 1;
    while start > 0 && is_word_char(&line.chars[start - 1].ch) {
        start -= 1;
    }
    while end < line.chars.len() && is_word_char(&line.chars[end].ch) {
        end += 1;
    }
    Some((
        TextPos {
            char: start,
            ..pos.clone()
        },
        TextPos { char: end, ..pos },
    ))
}

fn select_line_at(
    page: &crate::task::protocol::PageText,
    pos: TextPos,
) -> Option<(TextPos, TextPos)> {
    let line = page.blocks.get(pos.block)?.lines.get(pos.line)?;
    Some((
        TextPos {
            char: 0,
            ..pos.clone()
        },
        TextPos {
            char: line.chars.len(),
            ..pos
        },
    ))
}

fn hit_test_page_text(
    page: &crate::task::protocol::PageText,
    page_x: f32,
    page_y: f32,
) -> Option<TextPos> {
    let mut best: Option<(f32, TextPos)> = None;
    for (bi, block) in page.blocks.iter().enumerate() {
        for (li, line) in block.lines.iter().enumerate() {
            for (ci, ch) in line.chars.iter().enumerate() {
                let (x0, y0, x1, y1) = ch.bbox;
                let inside = page_x >= x0 && page_x <= x1 && page_y >= y0 && page_y <= y1;
                let cx = (x0 + x1) * 0.5;
                let cy = (y0 + y1) * 0.5;
                let dx = page_x - cx;
                let dy = page_y - cy;
                let dist = dx * dx + dy * dy;
                let pos = TextPos {
                    page: page.page_index,
                    block: bi,
                    line: li,
                    char: ci,
                };
                if inside {
                    return Some(pos);
                }
                if best.as_ref().map(|(d, _)| dist < *d).unwrap_or(true) {
                    best = Some((dist, pos));
                }
            }
        }
    }
    best.map(|(_, p)| p)
}

fn evict_text_cache(
    cache: &mut HashMap<usize, crate::task::protocol::PageText>,
    selected_pages: &HashSet<usize>,
    cap: usize,
) {
    if cache.len() <= cap {
        return;
    }
    let mut keys: Vec<usize> = cache.keys().copied().collect();
    keys.sort_unstable();
    for k in keys {
        if cache.len() <= cap {
            break;
        }
        if selected_pages.contains(&k) {
            continue;
        }
        cache.remove(&k);
    }
}

fn selected_text_for_view(view: &DocView) -> Option<String> {
    let sel = view.selection.as_ref()?;
    let text = selection_text(&view.text_cache, sel.anchor.clone(), sel.focus.clone());
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn print_status_message(result: Result<(), crate::print::PrintError>) -> Option<String> {
    match result {
        Ok(()) => Some("Print request sent".to_string()),
        Err(crate::print::PrintError::Cancelled) => None,
        Err(e) => Some(e.user_message()),
    }
}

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

fn hit_test_link(
    links: &[crate::task::protocol::LinkAnnotation],
    page_x: f32,
    page_y: f32,
) -> Option<usize> {
    links.iter().position(|l| {
        let (x0, y0, x1, y1) = l.bounds_pt;
        page_x >= x0 && page_x <= x1 && page_y >= y0 && page_y <= y1
    })
}

fn hit_test_stamp(
    stamps: &[crate::task::protocol::StampAnnotation],
    page_x: f32,
    page_y: f32,
) -> Option<usize> {
    stamps.iter().position(|s| {
        let (x0, y0, x1, y1) = s.bounds_pt;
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
    let lower = uri.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
    {
        return LinkTarget::ExternalUri(uri.to_string());
    }
    if uri.contains(':') {
        return LinkTarget::Unsupported;
    }
    LinkTarget::Unsupported
}

fn should_cancel_link_click(press: egui::Pos2, release: egui::Pos2, threshold: f32) -> bool {
    press.distance(release) > threshold
}

fn open_external_uri(uri: &str) -> Result<(), String> {
    open::that_detached(uri).map_err(|e| e.to_string())
}

fn accept_link_response(inflight: &mut HashSet<usize>, page_index: usize) -> bool {
    inflight.remove(&page_index)
}

fn request_page_links_if_needed(view: &mut DocView, page_index: usize) {
    if view.link_cache.contains_key(&page_index) || view.link_inflight.contains(&page_index) {
        return;
    }
    view.link_request_id += 1;
    let request_id = view.link_request_id;
    view.link_inflight.insert(page_index);
    let _ = view.worker.cmd_tx.send(Command::GetPageLinks {
        page_index,
        request_id,
    });
}

fn request_page_stamps_if_needed(view: &mut DocView, page_index: usize) {
    if view.stamp_cache.contains_key(&page_index) || view.stamp_inflight.contains(&page_index) {
        return;
    }
    view.stamp_request_id += 1;
    let request_id = view.stamp_request_id;
    view.stamp_inflight.insert(page_index);
    let _ = view.worker.cmd_tx.send(Command::GetPageStamps {
        page_index,
        request_id,
    });
}

/// Paint selection highlights so only the page background behind the glyphs
/// changes color: the highlight is composited as a mask texture that is
/// transparent over glyph (dark) pixels and opaque highlight over background
/// (light) pixels, so the text color itself is never altered.
fn request_page_text_if_needed(view: &mut DocView, page_index: usize) {
    if view.text_cache.contains_key(&page_index) || view.text_inflight.contains(&page_index) {
        return;
    }
    view.text_request_id += 1;
    let request_id = view.text_request_id;
    view.text_inflight.insert(page_index);
    let _ = view.worker.cmd_tx.send(Command::GetPageText {
        page_index,
        request_id,
    });
}

#[derive(Clone, Copy)]
struct ZoomAnchor {
    /// Where the zoom is anchored. `Pointer` keeps the content under the
    /// pointer stable; `Center` keeps the viewport center content stable
    /// (used when zooming via status bar buttons outside the doc area).
    anchor: ZoomAnchorMode,
    /// Screen position (for `Pointer`).
    pointer_pos: egui::Pos2,
    old_zoom: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum ZoomAnchorMode {
    Pointer,
    Center,
}

#[derive(Clone, Copy, PartialEq)]
enum TabShortcut {
    None,
    /// Switch to the Nth tab (0-based).
    Index(usize),
    Left,
    Right,
}

struct DocView {
    path: PathBuf,
    page_count: usize,
    page_sizes_pt: Vec<(f32, f32)>,
    page_bounds_pt: Vec<(f32, f32, f32, f32)>,
    zoom: f32,
    pending_zoom: Option<(f32, Instant)>,
    render_zoom_bucket: u32,
    request_id: u64,
    inflight: HashSet<RenderKey>,
    failed: HashSet<RenderKey>,
    cache: BitmapLruCache<RenderKey, CachedBitmap>,
    worker: WorkerHandle,
    current_page: usize,
    toc: Vec<crate::engine::toc::TocNode>,
    toc_visible: bool,
    toc_expanded: HashSet<u32>,
    scroll_to_page: Option<usize>,
    pending_scroll_y: Option<f32>,
    zoom_anchor: Option<ZoomAnchor>,
    last_scroll_y: f32,
    search_input: String,
    active_query: Option<String>,
    search_id_counter: u64,
    search_status: SearchStatus,
    search_total: usize,
    search_truncated: bool,
    matches_by_page: HashMap<usize, Vec<crate::task::protocol::SearchRect>>,
    global_matches: Vec<(usize, usize)>,
    current_match: Option<usize>,
    text_cache: HashMap<usize, crate::task::protocol::PageText>,
    text_inflight: HashSet<usize>,
    text_request_id: u64,
    selection: Option<SelectionState>,
    link_cache: HashMap<usize, Vec<crate::task::protocol::LinkAnnotation>>,
    link_inflight: HashSet<usize>,
    link_request_id: u64,
    pending_link: Option<PendingLink>,
    stamp_cache: HashMap<usize, Vec<crate::task::protocol::StampAnnotation>>,
    stamp_inflight: HashSet<usize>,
    stamp_request_id: u64,
    open_stamp: Option<crate::task::protocol::StampAnnotation>,
    stamp_detail_open: bool,
    status_notice: Option<String>,
    properties: Option<crate::task::protocol::DocumentProperties>,
    properties_request_id: u64,
    properties_loading: bool,
    properties_open: bool,
    page_input: String,
    layout_cache: Option<(f32, Vec<f32>, Vec<f32>, f32)>,
    rotation_degrees: i32,
    last_scroll_activity: Option<Instant>,
    last_zoom_activity: Option<Instant>,
    last_viewport: Option<egui::Rect>,
    cert_detail_selection: Option<(usize, usize)>,
    cert_modal_pos: Option<Pos2>,
    properties_modal_pos: Option<Pos2>,
    last_info_width_log: Option<String>,
    last_cert_hl_log: Option<String>,
    cert_detail_text: Option<String>,
}

fn install_cjk_fonts(ctx: &egui::Context) {
    let candidates: &[&str] = &[
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "/Library/Fonts/Arial Unicode.ttf",
        "C:\\Windows\\Fonts\\msyh.ttf",
        "C:\\Windows\\Fonts\\msyhbd.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    ];
    let mut loaded = None;
    for path in candidates {
        if let Ok(data) = std::fs::read(path) {
            loaded = Some((path.to_string(), data));
            break;
        }
    }
    let Some((path, data)) = loaded else {
        log::warn!("no CJK font found; Chinese characters may not render correctly");
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "cjk_fallback".to_owned(),
        Arc::new(egui::FontData::from_owned(data)),
    );
    if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        family.push("cjk_fallback".to_owned());
    }
    if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        family.push("cjk_fallback".to_owned());
    }
    ctx.set_fonts(fonts);
    log::info!("loaded CJK font fallback from {}", path);
}

pub struct PdfMateApp {
    tabs: Vec<Tab>,
    active_tab_id: Option<u64>,
    next_tab_id: u64,
    app_state: AppStateData,
    state_path: Option<PathBuf>,
    status_message: Option<String>,
    print_result_rx: Option<crossbeam_channel::Receiver<Result<(), crate::print::PrintError>>>,
    last_dark_pages_effective: Option<bool>,
    last_eye_care_effective: Option<bool>,
    last_repaint_cause_log: Option<Instant>,
    last_theme_applied: Option<(ThemePreference, Option<egui::Theme>)>,
    #[cfg(target_os = "macos")]
    native_menu: Option<crate::ui::macos_menu::NativeMenu>,
    initial_viewport_set: bool,
}

impl PdfMateApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_cjk_fonts(&cc.egui_ctx);
        let state_path = default_state_path();
        let app_state = state_path
            .as_ref()
            .map(|p| load_state(p))
            .unwrap_or_default();
        apply_theme_preference(&cc.egui_ctx, app_state.theme, cc.egui_ctx.system_theme());
        let (tabs, active_idx) =
            restored_tabs(&app_state.open_tabs, app_state.active_tab_path.as_deref());
        let active_tab_id = active_idx.and_then(|i| tabs.get(i).map(|t| t.id));
        let next_tab_id = tabs.iter().map(|t| t.id).max().unwrap_or(0) + 1;
        #[cfg(target_os = "macos")]
        let native_menu = {
            let recent_paths: Vec<String> = app_state
                .recent_files
                .iter()
                .map(|r| r.path.clone())
                .collect();
            match crate::ui::macos_menu::NativeMenu::build(&recent_paths) {
                Ok(m) => Some(m),
                Err(e) => {
                    log::warn!("failed to build native menu: {e}");
                    None
                }
            }
        };
        let mut app = Self {
            tabs,
            active_tab_id,
            next_tab_id,
            app_state,
            state_path,
            status_message: None,
            print_result_rx: None,
            last_dark_pages_effective: None,
            last_eye_care_effective: None,
            last_repaint_cause_log: None,
            last_theme_applied: None,
            #[cfg(target_os = "macos")]
            native_menu,
            initial_viewport_set: false,
        };
        if let Some(id) = app.active_tab_id {
            app.start_loading_tab(id);
        }
        app.persist_tabs_state();
        app
    }

    fn now_unix_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    }

    fn active_tab_index(&self) -> Option<usize> {
        self.active_tab_id
            .and_then(|id| self.tabs.iter().position(|t| t.id == id))
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.active_tab_index().and_then(|i| self.tabs.get(i))
    }

    fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.active_tab_index().and_then(|i| self.tabs.get_mut(i))
    }

    fn active_doc_mut(&mut self) -> Option<&mut DocView> {
        match self.active_tab_mut().map(|t| &mut t.state) {
            Some(TabState::Ready(view)) => Some(view.as_mut()),
            _ => None,
        }
    }

    fn persist_tabs_state(&mut self) {
        self.app_state.open_tabs = self.tabs.iter().map(|t| tab_path_key(&t.path)).collect();
        self.app_state.active_tab_path = self.active_tab().map(|t| tab_path_key(&t.path));
        self.persist_app_state();
    }

    fn start_loading_tab(&mut self, tab_id: u64) {
        let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };
        let path = self.tabs[idx].path.clone();
        let worker = spawn_worker();
        if let Err(e) = worker.cmd_tx.send(Command::Open {
            path: path.clone(),
            password: None,
        }) {
            self.tabs[idx].state = TabState::Error {
                message: format!("failed to send open command: {e}"),
            };
            return;
        }
        self.tabs[idx].state = TabState::Opening { worker };
    }

    fn save_active_reading_state(&mut self) {
        let Some((path_key, rs)) = (|| {
            let view = self.active_doc_mut()?;
            Some((
                normalize_path_key(&view.path),
                ReadingState {
                    page_index: view.current_page,
                    scroll_y: view.last_scroll_y,
                    zoom: view.zoom,
                },
            ))
        })() else {
            return;
        };
        self.app_state.set_reading_state(path_key, rs);
        self.persist_app_state();
    }

    fn open_or_activate_path(&mut self, path: PathBuf) {
        self.save_active_reading_state();
        let (active, opened_new) = open_or_activate_tab(
            &mut self.tabs,
            &mut self.next_tab_id,
            path.clone(),
            self.active_tab_id,
        );
        self.active_tab_id = active;
        if opened_new {
            if let Some(id) = active {
                self.start_loading_tab(id);
            }
            let path_key = tab_path_key(&path);
            self.app_state.record_recent(path_key, Self::now_unix_ms());
        } else if let Some(id) = active {
            let is_pending = self
                .tabs
                .iter()
                .find(|t| t.id == id)
                .map(|t| matches!(t.state, TabState::Pending | TabState::Error { .. }))
                .unwrap_or(false);
            if is_pending {
                self.start_loading_tab(id);
            }
        }
        self.persist_tabs_state();
    }

    fn close_tab(&mut self, tab_id: u64) {
        let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };
        if self.active_tab_id == Some(tab_id) {
            self.save_active_reading_state();
        }
        let mut tab = self.tabs.remove(idx);
        match &mut tab.state {
            TabState::Ready(view) => {
                let _ = view.worker.cmd_tx.send(Command::Close);
                if let Some(join) = view.worker.join.take() {
                    let _ = join.join();
                }
            }
            TabState::Opening { worker } | TabState::PasswordPrompt { worker, .. } => {
                let _ = worker.cmd_tx.send(Command::Close);
                if let Some(join) = worker.join.take() {
                    let _ = join.join();
                }
            }
            TabState::Pending | TabState::Error { .. } => {}
        }
        if self.active_tab_id == Some(tab_id) {
            self.active_tab_id = self
                .tabs
                .get(idx)
                .or_else(|| idx.checked_sub(1).and_then(|i| self.tabs.get(i)))
                .map(|t| t.id);
            if let Some(id) = self.active_tab_id {
                let pending = self
                    .tabs
                    .iter()
                    .any(|t| t.id == id && matches!(t.state, TabState::Pending));
                if pending {
                    self.start_loading_tab(id);
                }
            }
        }
        self.persist_tabs_state();
    }

    fn switch_to_tab(&mut self, tab_id: u64) {
        if self.active_tab_id == Some(tab_id) {
            return;
        }
        self.save_active_reading_state();
        self.active_tab_id = Some(tab_id);
        let pending = self.tabs.iter().any(|t| {
            t.id == tab_id && matches!(t.state, TabState::Pending | TabState::Error { .. })
        });
        if pending {
            self.start_loading_tab(tab_id);
        }
        self.persist_tabs_state();
    }

    fn switch_tab_index(&mut self, index: usize) {
        let Some(tab_id) = self.tabs.get(index).map(|t| t.id) else {
            return;
        };
        self.switch_to_tab(tab_id);
    }

    fn persist_app_state(&self) {
        if let Some(path) = &self.state_path {
            if let Err(e) = save_state(path, &self.app_state) {
                log::warn!("failed to save app state {}: {e}", path.display());
            }
        }
    }

    fn poll_worker(&mut self, ctx: &egui::Context) {
        // Pre-create GPU textures for freshly rendered pages so later fast
        // scrolling finds them ready even though uploads are deferred while
        // interacting. Capped per frame to avoid upload spikes.
        let dark_pages = self.last_dark_pages_effective.unwrap_or(false);
        let eye_care = self.last_eye_care_effective.unwrap_or(false);
        let mut textures_created = 0usize;
        let mut idx = 0;
        while idx < self.tabs.len() {
            let tab_id = self.tabs[idx].id;
            let path = self.tabs[idx].path.clone();
            let mut state = std::mem::replace(&mut self.tabs[idx].state, TabState::Pending);
            match &mut state {
                TabState::Opening { worker } => {
                    let mut became_ready: Option<Box<DocView>> = None;
                    let mut became_error: Option<String> = None;
                    let mut became_password: Option<(PathBuf, bool)> = None;
                    loop {
                        match worker.event_rx.try_recv() {
                            Ok(event) => match event {
                                WorkerEvent::Opened {
                                    page_count,
                                    page_sizes_pt,
                                    page_bounds_pt,
                                    failed_pages,
                                    toc,
                                } => {
                                    if page_count == 0 || page_sizes_pt.is_empty() {
                                        became_error = Some("PDF has no pages".to_string());
                                        break;
                                    }
                                    let mut toc_expanded = HashSet::new();
                                    for node in &toc {
                                        toc_expanded.insert(node.id);
                                    }
                                    let mut view = DocView {
                                        path: path.clone(),
                                        page_count,
                                        page_sizes_pt,
                                        page_bounds_pt,
                                        zoom: 1.0,
                                        pending_zoom: None,
                                        render_zoom_bucket: 100,
                                        request_id: 1,
                                        inflight: HashSet::new(),
                                        failed: HashSet::new(),
                                        cache: BitmapLruCache::new(DEFAULT_CACHE_BYTES),
                                        worker: spawn_worker(), // placeholder, replaced below
                                        current_page: 0,
                                        toc,
                                        toc_visible: false,
                                        toc_expanded,
                                        scroll_to_page: None,
                                        pending_scroll_y: None,
                                        zoom_anchor: None,
                                        last_scroll_y: 0.0,
                                        search_input: String::new(),
                                        active_query: None,
                                        search_id_counter: 0,
                                        search_status: SearchStatus::Idle,
                                        search_total: 0,
                                        search_truncated: false,
                                        matches_by_page: HashMap::new(),
                                        global_matches: Vec::new(),
                                        current_match: None,
                                        text_cache: HashMap::new(),
                                        text_inflight: HashSet::new(),
                                        text_request_id: 0,
                                        selection: None,
                                        link_cache: HashMap::new(),
                                        link_inflight: HashSet::new(),
                                        link_request_id: 0,
                                        pending_link: None,
                                        stamp_cache: HashMap::new(),
                                        stamp_inflight: HashSet::new(),
                                        stamp_request_id: 0,
                                        open_stamp: None,
                                        stamp_detail_open: false,
                                        status_notice: None,
                                        properties: None,
                                        properties_request_id: 0,
                                        properties_loading: false,
                                        properties_open: false,
                                        page_input: "1".to_string(),
                                        layout_cache: None,
                                        rotation_degrees: 0,
                                        last_scroll_activity: None,
                                        last_zoom_activity: None,
                                        last_viewport: None,
                                        cert_detail_selection: None,
                                        cert_modal_pos: None,
                                        properties_modal_pos: None,
                                        last_info_width_log: None,
                                        last_cert_hl_log: None,
                                        cert_detail_text: None,
                                    };
                                    let path_key = normalize_path_key(&view.path);
                                    self.app_state
                                        .record_recent(path_key.clone(), Self::now_unix_ms());
                                    if let Some(restore) = self.app_state.reading_state(&path_key) {
                                        let clamped = clamp_reading_state(
                                            restore, page_count, MIN_ZOOM, MAX_ZOOM,
                                        );
                                        view.zoom = clamped.zoom;
                                        view.render_zoom_bucket =
                                            scale_bucket_for_zoom(clamped.zoom);
                                        view.current_page = clamped.page_index;
                                        view.last_scroll_y = clamped.scroll_y;
                                        view.scroll_to_page = Some(clamped.page_index);
                                        view.pending_scroll_y = Some(clamped.scroll_y);
                                    } else {
                                        let page_w = view
                                            .page_sizes_pt
                                            .first()
                                            .map(|(w, _)| *w)
                                            .unwrap_or(612.0)
                                            .max(1.0);
                                        let screen_w = ctx.content_rect().width();
                                        let sidebar_w = if view.toc_visible { 344.0 } else { 44.0 };
                                        let avail_w = (screen_w - sidebar_w).max(200.0);
                                        let fit =
                                            ((avail_w - 40.0) / page_w).clamp(MIN_ZOOM, MAX_ZOOM);
                                        let default_zoom = (fit * 0.8).clamp(MIN_ZOOM, MAX_ZOOM);
                                        view.zoom = default_zoom;
                                        view.render_zoom_bucket =
                                            scale_bucket_for_zoom(default_zoom);
                                    }
                                    self.app_state.set_reading_state(
                                        path_key,
                                        ReadingState {
                                            page_index: view.current_page,
                                            scroll_y: view.last_scroll_y,
                                            zoom: view.zoom,
                                        },
                                    );
                                    self.persist_app_state();
                                    for page_index in failed_pages {
                                        view.failed.insert(RenderKey {
                                            page_index,
                                            scale_bucket: view.render_zoom_bucket,
                                            rotation_degrees: view.rotation_degrees,
                                            dpr_bucket: dpr_bucket(ctx.pixels_per_point()),
                                        });
                                    }
                                    // move worker into view
                                    let old_worker = std::mem::replace(worker, spawn_worker());
                                    // shutdown the placeholder worker we just put in state
                                    let mut placeholder = view.worker;
                                    let _ = placeholder.cmd_tx.send(Command::Close);
                                    if let Some(join) = placeholder.join.take() {
                                        let _ = join.join();
                                    }
                                    view.worker = old_worker;
                                    became_ready = Some(Box::new(view));
                                    ctx.request_repaint();
                                    break;
                                }
                                WorkerEvent::PasswordRequired {
                                    path: pw_path,
                                    was_wrong,
                                } => {
                                    became_password = Some((pw_path, was_wrong));
                                    break;
                                }
                                WorkerEvent::Fatal(msg) => {
                                    became_error = Some(msg);
                                    break;
                                }
                                WorkerEvent::PageReady { .. } | WorkerEvent::PageFailed { .. } => {}
                                _ => {}
                            },
                            Err(crossbeam_channel::TryRecvError::Empty) => break,
                            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                                became_error = Some(
                                    "worker disconnected; please reopen the document".to_string(),
                                );
                                break;
                            }
                        }
                    }
                    if let Some((pw_path, was_wrong)) = became_password {
                        let old_worker = std::mem::replace(worker, spawn_worker());
                        // shutdown dummy
                        let _ = worker.cmd_tx.send(Command::Close);
                        if let Some(join) = worker.join.take() {
                            let _ = join.join();
                        }
                        state = TabState::PasswordPrompt {
                            worker: old_worker,
                            path: pw_path,
                            input: String::new(),
                            was_wrong,
                        };
                        ctx.request_repaint();
                    } else if let Some(msg) = became_error {
                        state = TabState::Error { message: msg };
                    } else if let Some(view) = became_ready {
                        state = TabState::Ready(view);
                    } else {
                        // keep Opening
                    }
                }
                TabState::Ready(view) => {
                    let mut fatal: Option<String> = None;
                    loop {
                        match view.worker.event_rx.try_recv() {
                            Ok(event) => match event {
                                WorkerEvent::Opened { .. } => {}
                                WorkerEvent::PageReady { page, request_id } => {
                                    let key = RenderKey {
                                        page_index: page.page_index,
                                        scale_bucket: page.scale_bucket,
                                        rotation_degrees: view.rotation_degrees,
                                        dpr_bucket: page.dpr_bucket,
                                    };
                                    view.inflight.remove(&key);
                                    if !is_current(request_id, view.request_id) {
                                        continue;
                                    }
                                    view.failed.remove(&key);
                                    let bytes = page.rgba.len();
                                    let mut cached = CachedBitmap {
                                        rgba: page.rgba,
                                        width: page.width,
                                        height: page.height,
                                        texture: None,
                                    };
                                    if textures_created < 4 {
                                        cached.texture = Some(make_page_texture(
                                            ctx, key, &cached, dark_pages, eye_care,
                                        ));
                                        textures_created += 1;
                                    }
                                    let evicted = view.cache.put(key, cached, bytes);
                                    for (_, mut _ev) in evicted {
                                        _ev.texture = None;
                                    }
                                    ctx.request_repaint();
                                }
                                WorkerEvent::PageFailed {
                                    key,
                                    request_id,
                                    error,
                                } => {
                                    view.inflight.remove(&key);
                                    if is_current(request_id, view.request_id) {
                                        view.failed.insert(key);
                                        log::warn!("page render failed: {error}");
                                        ctx.request_repaint();
                                    }
                                }
                                WorkerEvent::Fatal(msg) => {
                                    fatal = Some(msg);
                                    break;
                                }
                                WorkerEvent::SearchStarted { search_id, .. } => {
                                    if search_event_is_current(search_id, view.search_id_counter) {
                                        view.search_status = SearchStatus::Running;
                                    }
                                }
                                WorkerEvent::SearchPageResult {
                                    search_id,
                                    page_index,
                                    matches,
                                } => {
                                    if search_event_is_current(search_id, view.search_id_counter)
                                        && !matches.is_empty()
                                    {
                                        let start_idx = view
                                            .matches_by_page
                                            .get(&page_index)
                                            .map(|v| v.len())
                                            .unwrap_or(0);
                                        let page_matches =
                                            view.matches_by_page.entry(page_index).or_default();
                                        for (i, m) in matches.iter().enumerate() {
                                            page_matches.push(*m);
                                            view.global_matches.push((page_index, start_idx + i));
                                        }
                                        view.search_total = view.global_matches.len();
                                        if view.current_match.is_none() {
                                            view.current_match = Some(0);
                                            if let Some((p, mi)) =
                                                view.global_matches.first().copied()
                                            {
                                                if let Some(y) = match_scroll_y(view, p, mi) {
                                                    view.pending_scroll_y = Some(y);
                                                    view.scroll_to_page = None;
                                                } else {
                                                    view.scroll_to_page = Some(p);
                                                }
                                            }
                                        }
                                    }
                                }
                                WorkerEvent::SearchFinished {
                                    search_id,
                                    total_matches,
                                    truncated,
                                } => {
                                    if search_event_is_current(search_id, view.search_id_counter) {
                                        view.search_status = SearchStatus::Done;
                                        view.search_total = total_matches;
                                        view.search_truncated = truncated;
                                    }
                                }
                                WorkerEvent::SearchCancelled { search_id } => {
                                    if search_event_is_current(search_id, view.search_id_counter) {
                                        view.search_status = SearchStatus::Cancelled;
                                    }
                                }
                                WorkerEvent::SearchFailed { search_id, message } => {
                                    if search_event_is_current(search_id, view.search_id_counter) {
                                        view.search_status = SearchStatus::Failed(message);
                                    }
                                }
                                WorkerEvent::PageTextReady {
                                    request_id: _,
                                    text,
                                } => {
                                    if view.text_inflight.remove(&text.page_index) {
                                        view.text_cache.insert(text.page_index, text);
                                        let selected_pages = view
                                            .selection
                                            .as_ref()
                                            .map(|s| {
                                                let (start, end) = ordered_text_pos(
                                                    s.anchor.clone(),
                                                    s.focus.clone(),
                                                );
                                                (start.page..=end.page).collect::<HashSet<usize>>()
                                            })
                                            .unwrap_or_default();
                                        evict_text_cache(&mut view.text_cache, &selected_pages, 32);
                                    }
                                }
                                WorkerEvent::PageTextFailed {
                                    request_id: _,
                                    page_index,
                                    message,
                                } => {
                                    if view.text_inflight.remove(&page_index) {
                                        log::warn!("page text failed: {page_index}: {message}");
                                    }
                                }
                                WorkerEvent::PageLinksReady {
                                    request_id: _,
                                    page_index,
                                    links,
                                } => {
                                    if accept_link_response(&mut view.link_inflight, page_index) {
                                        view.link_cache.insert(page_index, links);
                                    }
                                }
                                WorkerEvent::PageLinksFailed {
                                    request_id: _,
                                    page_index,
                                    message,
                                } => {
                                    if accept_link_response(&mut view.link_inflight, page_index) {
                                        log::warn!("page links failed: {page_index}: {message}");
                                    }
                                }
                                WorkerEvent::PageStampsReady {
                                    request_id: _,
                                    page_index,
                                    stamps,
                                } => {
                                    if view.stamp_inflight.remove(&page_index) {
                                        view.stamp_cache.insert(page_index, stamps);
                                    }
                                }
                                WorkerEvent::PageStampsFailed {
                                    request_id: _,
                                    page_index,
                                    message,
                                } => {
                                    if view.stamp_inflight.remove(&page_index) {
                                        log::warn!("page stamps failed: {page_index}: {message}");
                                    }
                                }
                                WorkerEvent::DocumentPropertiesReady { request_id, props } => {
                                    if request_id == view.properties_request_id {
                                        view.properties_loading = false;
                                        view.properties = Some(props);
                                    }
                                }
                                WorkerEvent::DocumentPropertiesFailed {
                                    request_id,
                                    message,
                                } => {
                                    if request_id == view.properties_request_id {
                                        view.properties_loading = false;
                                        log::warn!("document properties failed: {message}");
                                        view.status_notice = Some(format!(
                                            "Failed to load document properties: {message}"
                                        ));
                                    }
                                }
                                WorkerEvent::PasswordRequired { .. } => {
                                    // unexpected in ready state; ignore
                                }
                            },
                            Err(crossbeam_channel::TryRecvError::Empty) => break,
                            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                                fatal = Some(
                                    "worker disconnected; please reopen the document".to_string(),
                                );
                                break;
                            }
                        }
                    }
                    if let Some(msg) = fatal {
                        state = TabState::Error { message: msg };
                    }
                }
                TabState::Pending | TabState::PasswordPrompt { .. } | TabState::Error { .. } => {}
            }
            if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.state = state;
            }
            idx += 1;
        }
    }
}

fn scale_bucket_for_zoom(zoom: f32) -> u32 {
    ((zoom * 10.0).round() as u32) * 10
}

fn dpr_bucket(pixels_per_point: f32) -> u32 {
    (pixels_per_point * 100.0).round().clamp(10.0, 400.0) as u32
}

fn abort_current_render(worker: &WorkerHandle) {
    if let Ok(g) = worker.render_abort.lock() {
        let ptr = *g;
        if ptr != 0 {
            unsafe {
                (*(ptr as *mut mupdf_sys::fz_cookie)).abort = 1;
            }
        }
    }
}

fn set_zoom_with_activity(view: &mut DocView, zoom: f32, now: Instant) {
    let changed = (view.zoom - zoom).abs() > f32::EPSILON;
    view.zoom = zoom;
    if changed {
        view.last_zoom_activity = Some(now);
    }
    view.pending_zoom = Some((zoom, now));
}

/// Set a new zoom and record the anchor that keeps the zoomed content stable.
/// `Pointer` anchoring is used when the pointer is inside the document area;
/// otherwise (status bar buttons, no pointer) the viewport center is used.
fn set_zoom_anchored(view: &mut DocView, zoom: f32, pointer_pos: Option<egui::Pos2>, now: Instant) {
    if (view.zoom - zoom).abs() > f32::EPSILON {
        let anchor = pointer_pos
            .zip(view.last_viewport)
            .map(|(pos, r)| {
                if r.contains(pos) {
                    (ZoomAnchorMode::Pointer, pos)
                } else {
                    (ZoomAnchorMode::Center, r.center())
                }
            })
            .or_else(|| {
                view.last_viewport
                    .map(|r| (ZoomAnchorMode::Center, r.center()))
            });
        if let Some((mode, pos)) = anchor {
            log::debug!(
                "zoom anchor set: mode={:?} pos=({:.1},{:.1}) old={:.3} new={:.3}",
                mode,
                pos.x,
                pos.y,
                view.zoom,
                zoom
            );
            view.zoom_anchor = Some(ZoomAnchor {
                anchor: mode,
                pointer_pos: pos,
                old_zoom: view.zoom,
            });
            view.pending_scroll_y = None;
            view.scroll_to_page = None;
        }
    }
    set_zoom_with_activity(view, zoom, now);
}

fn effective_page_dim(w: f32, h: f32, rotation_degrees: i32) -> (f32, f32) {
    let rot = rotation_degrees.rem_euclid(360);
    if rot == 90 || rot == 270 {
        (h, w)
    } else {
        (w, h)
    }
}

/// Map a point in unrotated page coords to rotated page coords (origin 0,0, effective dims).
fn page_point_to_rotated(px: f32, py: f32, pw: f32, ph: f32, rot: i32) -> (f32, f32) {
    let rot = rot.rem_euclid(360);
    match rot {
        90 => (ph - py, px),
        180 => (pw - px, ph - py),
        270 => (py, pw - px),
        _ => (px, py),
    }
}

/// Map a point in rotated page coords back to unrotated page coords.
fn rotated_point_to_page(rx: f32, ry: f32, pw: f32, ph: f32, rot: i32) -> (f32, f32) {
    let rot = rot.rem_euclid(360);
    match rot {
        90 => (ry, ph - rx),
        180 => (pw - rx, ph - ry),
        270 => (pw - ry, rx),
        _ => (rx, ry),
    }
}

fn page_rect_to_rotated(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    pw: f32,
    ph: f32,
    rot: i32,
) -> (f32, f32, f32, f32) {
    let (ax, ay) = page_point_to_rotated(x0, y0, pw, ph, rot);
    let (bx, by) = page_point_to_rotated(x1, y1, pw, ph, rot);
    (ax.min(bx), ay.min(by), ax.max(bx), ay.max(by))
}

fn is_current(request_id: u64, current: u64) -> bool {
    request_id == current
}

fn next_match_index(current: Option<usize>, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match current {
        Some(i) => (i + 1) % len,
        None => 0,
    })
}

fn prev_match_index(current: Option<usize>, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match current {
        Some(0) | None => len - 1,
        Some(i) => i - 1,
    })
}

fn search_event_is_current(event_id: u64, current_id: u64) -> bool {
    event_id == current_id
}

fn should_start_search(active_query: Option<&str>, input: &str, has_results: bool) -> bool {
    if input.trim().is_empty() {
        return false;
    }
    match active_query {
        Some(q) if q == input => !has_results,
        _ => true,
    }
}

fn search_status_text(view: &DocView) -> String {
    match &view.search_status {
        SearchStatus::Idle => String::new(),
        SearchStatus::Running => {
            if view.search_total > 0 {
                format!("Searching... {} found", view.search_total)
            } else {
                "Searching...".to_string()
            }
        }
        SearchStatus::Done => {
            if view.search_total == 0 {
                "No matches".to_string()
            } else if view.search_truncated {
                format!("{} matches (truncated)", view.search_total)
            } else if let Some(idx) = view.current_match {
                format!("{}/{}", idx + 1, view.search_total)
            } else {
                format!("{} matches", view.search_total)
            }
        }
        SearchStatus::Cancelled => "Cancelled".to_string(),
        SearchStatus::Failed(msg) => format!("Search failed: {msg}"),
    }
}

fn map_search_rect_to_screen(
    r: crate::task::protocol::SearchRect,
    bounds: (f32, f32, f32, f32),
    page_rect: egui::Rect,
    zoom: f32,
    pw: f32,
    ph: f32,
    rotation_degrees: i32,
) -> egui::Rect {
    let (bx0, by0, _, _) = bounds;
    let (rx0, ry0, rx1, ry1) = page_rect_to_rotated(
        r.x0 - bx0,
        r.y0 - by0,
        r.x1 - bx0,
        r.y1 - by0,
        pw,
        ph,
        rotation_degrees,
    );
    let x0 = page_rect.left() + rx0 * zoom;
    let y0 = page_rect.top() + ry0 * zoom;
    let x1 = page_rect.left() + rx1 * zoom;
    let y1 = page_rect.top() + ry1 * zoom;
    egui::Rect::from_min_max(
        egui::pos2(x0.min(x1), y0.min(y1)),
        egui::pos2(x0.max(x1), y0.max(y1)),
    )
}

/// New scroll offset that keeps the content under `cursor_y` in place while
/// the content scales by `ratio` (new_zoom / old_zoom).
fn anchored_scroll_y(scroll_y: f32, cursor_y: f32, ratio: f32) -> f32 {
    ((scroll_y + cursor_y) * ratio - cursor_y).max(0.0)
}

fn match_scroll_y(view: &DocView, page_index: usize, match_in_page: usize) -> Option<f32> {
    let matches = view.matches_by_page.get(&page_index)?;
    let r = matches.get(match_in_page)?;
    let bounds = view.page_bounds_pt.get(page_index).copied()?;
    let mut y = 0.0f32;
    for i in 0..page_index {
        let (pw, ph) = view.page_sizes_pt.get(i).copied().unwrap_or((0.0, 0.0));
        let (_ew, eh) = effective_page_dim(pw, ph, view.rotation_degrees);
        y += eh * view.zoom + PAGE_GAP_PT * view.zoom;
    }
    let (pw, ph) = view.page_sizes_pt.get(page_index).copied()?;
    let (rx0, ry0, rx1, ry1) = page_rect_to_rotated(
        r.x0 - bounds.0,
        r.y0 - bounds.1,
        r.x1 - bounds.0,
        r.y1 - bounds.1,
        pw,
        ph,
        view.rotation_degrees,
    );
    let _ = (rx0, rx1, ry1);
    let target = y + ry0 * view.zoom - 24.0;
    Some(target.max(0.0))
}

#[cfg(test)]
#[allow(clippy::items_after_test_module)]
mod tests {
    use super::*;
    use crate::task::protocol::{PageText, TextBlock, TextChar, TextLine};

    #[test]
    fn quantizes_zoom_to_bucket() {
        assert_eq!(scale_bucket_for_zoom(1.01), 100);
        assert_eq!(scale_bucket_for_zoom(1.26), 130);
    }

    #[test]
    fn display_recent_path_keeps_full_when_short() {
        let p = "/Users/me/docs/file.pdf";
        assert_eq!(display_recent_path(p, 80), p);
    }

    #[test]
    fn display_recent_path_elides_leading_dirs() {
        let p = "/Users/me/very/long/deeply/nested/path/to/file.pdf";
        let out = display_recent_path(p, 30);
        assert!(out.starts_with("…/"));
        assert!(out.ends_with("file.pdf"));
        assert!(out.chars().count() <= 30);
    }

    #[test]
    fn display_recent_path_keeps_at_least_tail() {
        let p = "/a/b/c/d/e/f/g/h/i/j/file.pdf";
        let out = display_recent_path(p, 16);
        assert!(out.contains("file.pdf"));
    }

    #[test]
    fn display_recent_path_always_preserves_filename() {
        let p = "/very/long/path/to/important-document-name.pdf";
        let out = display_recent_path(p, 20);
        assert!(out.contains("important-document-name.pdf"));
    }

    #[test]
    fn zoom_anchor_keeps_pointer_content_stable() {
        let scroll_y = 400.0;
        let cursor_y = 150.0;
        let ratio = 2.0;
        let new_scroll = anchored_scroll_y(scroll_y, cursor_y, ratio);
        assert_eq!(new_scroll, (scroll_y + cursor_y) * ratio - cursor_y);
    }

    #[test]
    fn zoom_anchor_clamps_at_top() {
        assert_eq!(anchored_scroll_y(10.0, 50.0, 0.5), 0.0);
    }

    #[test]
    fn darken_color_reduces_lightness() {
        let base = Color32::from_rgb(240, 240, 240);
        let dark = darken_color(base, 0.08);
        assert!(dark.r() < base.r());
        assert!(dark.g() < base.g());
        assert!(dark.b() < base.b());
        assert_eq!(darken_color(Color32::BLACK, 0.08), Color32::BLACK);
    }

    #[test]
    fn stale_generation_is_discarded() {
        assert!(!is_current(2, 3));
        assert!(is_current(3, 3));
    }

    #[test]
    fn stale_render_result_is_ignored_when_request_id_changes() {
        let current_request_id = 10;
        assert!(!is_current(9, current_request_id));
        assert!(!is_current(11, current_request_id));
        assert!(is_current(10, current_request_id));
    }

    #[test]
    fn next_match_wraps_around() {
        assert_eq!(next_match_index(Some(0), 3), Some(1));
        assert_eq!(next_match_index(Some(2), 3), Some(0));
        assert_eq!(next_match_index(None, 3), Some(0));
    }

    #[test]
    fn stale_search_event_is_ignored() {
        assert!(!search_event_is_current(5, 6));
        assert!(search_event_is_current(6, 6));
    }

    #[test]
    fn enter_on_same_query_without_results_starts_search() {
        assert!(should_start_search(Some("abc"), "abc", false));
        assert!(!should_start_search(Some("abc"), "abc", true));
        assert!(should_start_search(Some("abc"), "def", true));
    }

    #[test]
    fn maps_search_rect_with_nonzero_bounds_origin() {
        let rect = crate::task::protocol::SearchRect {
            x0: 110.0,
            y0: 20.0,
            x1: 130.0,
            y1: 40.0,
        };
        let bounds = (100.0, 10.0, 200.0, 110.0);
        let page_rect = egui::Rect::from_min_size(egui::pos2(50.0, 80.0), egui::vec2(200.0, 200.0));
        let mapped = map_search_rect_to_screen(rect, bounds, page_rect, 2.0, 100.0, 100.0, 0);
        assert_eq!(mapped.min.x, 70.0);
        assert_eq!(mapped.min.y, 100.0);
        assert_eq!(mapped.max.x, 110.0);
        assert_eq!(mapped.max.y, 140.0);
    }

    #[test]
    fn selection_range_orders_across_pages() {
        let a = TextPos {
            page: 2,
            block: 0,
            line: 0,
            char: 1,
        };
        let b = TextPos {
            page: 1,
            block: 3,
            line: 2,
            char: 0,
        };
        let (start, end) = ordered_text_pos(a.clone(), b.clone());
        assert_eq!(start, b);
        assert_eq!(end, a);
    }

    #[test]
    fn selection_text_joins_lines_with_newline() {
        let mut pages = HashMap::new();
        pages.insert(
            0,
            PageText {
                page_index: 0,
                bounds_pt: (0.0, 0.0, 100.0, 100.0),
                blocks: vec![TextBlock {
                    bbox: (0.0, 0.0, 100.0, 100.0),
                    lines: vec![
                        TextLine {
                            bbox: (0.0, 0.0, 100.0, 20.0),
                            chars: vec![
                                TextChar {
                                    bbox: (0.0, 0.0, 10.0, 10.0),
                                    ch: "H".into(),
                                },
                                TextChar {
                                    bbox: (10.0, 0.0, 20.0, 10.0),
                                    ch: "i".into(),
                                },
                            ],
                        },
                        TextLine {
                            bbox: (0.0, 20.0, 100.0, 40.0),
                            chars: vec![TextChar {
                                bbox: (0.0, 20.0, 10.0, 30.0),
                                ch: "!".into(),
                            }],
                        },
                    ],
                }],
            },
        );
        let start = TextPos {
            page: 0,
            block: 0,
            line: 0,
            char: 0,
        };
        let end = TextPos {
            page: 0,
            block: 0,
            line: 1,
            char: 1,
        };
        assert_eq!(selection_text(&pages, start, end), "Hi\n!");
    }

    fn sample_page_text() -> PageText {
        PageText {
            page_index: 0,
            bounds_pt: (0.0, 0.0, 200.0, 100.0),
            blocks: vec![TextBlock {
                bbox: (0.0, 0.0, 200.0, 20.0),
                lines: vec![TextLine {
                    bbox: (0.0, 0.0, 200.0, 20.0),
                    chars: vec![
                        TextChar {
                            bbox: (0.0, 0.0, 10.0, 10.0),
                            ch: "H".into(),
                        },
                        TextChar {
                            bbox: (10.0, 0.0, 20.0, 10.0),
                            ch: "i".into(),
                        },
                        TextChar {
                            bbox: (20.0, 0.0, 30.0, 10.0),
                            ch: " ".into(),
                        },
                        TextChar {
                            bbox: (30.0, 0.0, 40.0, 10.0),
                            ch: "!".into(),
                        },
                    ],
                }],
            }],
        }
    }

    #[test]
    fn double_click_selects_word() {
        let page = sample_page_text();
        let (start, end) = select_word_at(
            &page,
            TextPos {
                page: 0,
                block: 0,
                line: 0,
                char: 1,
            },
        )
        .unwrap();
        assert_eq!(start.char, 0);
        assert_eq!(end.char, 2);
    }

    #[test]
    fn triple_click_selects_line() {
        let page = sample_page_text();
        let (start, end) = select_line_at(
            &page,
            TextPos {
                page: 0,
                block: 0,
                line: 0,
                char: 3,
            },
        )
        .unwrap();
        assert_eq!(start.char, 0);
        assert_eq!(end.char, 4);
    }

    fn sample_page_text_with_page(i: usize) -> PageText {
        let mut p = sample_page_text();
        p.page_index = i;
        p
    }

    #[test]
    fn text_cache_evicts_oldest_non_selected_page() {
        let mut cache = HashMap::new();
        for i in 0..33usize {
            cache.insert(i, sample_page_text_with_page(i));
        }
        let selected = std::collections::HashSet::from([31usize]);
        evict_text_cache(&mut cache, &selected, 32);
        assert_eq!(cache.len(), 32);
        assert!(cache.contains_key(&31));
    }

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

    #[test]
    fn print_ok_reports_request_sent() {
        let msg = print_status_message(Ok(()));
        assert_eq!(msg.as_deref(), Some("Print request sent"));
    }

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

    #[test]
    fn link_response_accepted_for_any_inflight_page() {
        let mut inflight = HashSet::from([0usize, 1usize]);
        assert!(accept_link_response(&mut inflight, 0));
        assert!(inflight.contains(&1));
        assert!(!inflight.contains(&0));
    }

    #[test]
    fn classify_file_uri_as_unsupported() {
        let link = crate::task::protocol::LinkAnnotation {
            bounds_pt: (0.0, 0.0, 1.0, 1.0),
            target_page: None,
            uri: "file:///etc/passwd".into(),
        };
        assert_eq!(classify_link_target(&link), LinkTarget::Unsupported);
    }

    #[test]
    fn display_meta_value_empty_becomes_dash() {
        assert_eq!(display_meta_value(""), "-");
        assert_eq!(display_meta_value("  "), "-");
        assert_eq!(display_meta_value("Alice"), "Alice");
    }

    #[test]
    fn format_file_size_human_readable() {
        assert_eq!(format_file_size(0), "0 B");
        assert_eq!(format_file_size(1024), "1.00 KB");
        assert_eq!(format_file_size(1024 * 1024), "1.00 MB");
    }

    #[test]
    fn effective_dark_mode_respects_preference() {
        assert!(effective_dark_mode(
            ThemePreference::Dark,
            Some(egui::Theme::Light)
        ));
        assert!(!effective_dark_mode(
            ThemePreference::Light,
            Some(egui::Theme::Dark)
        ));
        assert!(!effective_dark_mode(
            ThemePreference::EyeCare,
            Some(egui::Theme::Dark)
        ));
    }

    #[test]
    fn effective_dark_pages_follows_theme() {
        assert!(effective_dark_pages(
            ThemePreference::Dark,
            Some(egui::Theme::Light)
        ));
        assert!(!effective_dark_pages(
            ThemePreference::Light,
            Some(egui::Theme::Dark)
        ));
        assert!(!effective_dark_pages(
            ThemePreference::EyeCare,
            Some(egui::Theme::Light)
        ));
    }

    #[test]
    fn eye_care_mode_only_matches_eye_care_theme() {
        assert!(effective_eye_care(ThemePreference::EyeCare));
        assert!(!effective_eye_care(ThemePreference::Light));
        assert!(!effective_eye_care(ThemePreference::Dark));
    }

    #[test]
    fn dark_pages_mapping_uses_dark_gray_background() {
        let mut rgba = vec![255, 255, 255, 200, 0, 0, 0, 128];
        apply_dark_pages_to_rgba(&mut rgba);
        // white -> dark gray (not pure black)
        assert!(rgba[0] >= 30 && rgba[0] <= 60);
        assert!(rgba[1] >= 30 && rgba[1] <= 60);
        assert!(rgba[2] >= 30 && rgba[2] <= 60);
        assert_eq!(rgba[3], 200);
        // black -> light text
        assert!(rgba[4] >= 210 && rgba[5] >= 210 && rgba[6] >= 210);
        assert_eq!(rgba[7], 128);
    }

    #[test]
    fn tab_title_uses_filename() {
        let title = tab_title(&PathBuf::from("/tmp/report.pdf"));
        assert_eq!(title, "report.pdf");
    }

    #[test]
    fn open_or_activate_dedupes_by_path() {
        let mut tabs = vec![Tab {
            id: 1,
            path: PathBuf::from("/tmp/a.pdf"),
            state: TabState::Pending,
        }];
        let active = Some(1u64);
        let (active, opened_new) =
            open_or_activate_tab(&mut tabs, &mut 2u64, PathBuf::from("/tmp/a.pdf"), active);
        assert_eq!(active, Some(1));
        assert!(!opened_new);
        assert_eq!(tabs.len(), 1);
    }

    #[test]
    fn close_tab_selects_right_then_left() {
        let mut tabs = vec![
            Tab {
                id: 1,
                path: PathBuf::from("/a.pdf"),
                state: TabState::Pending,
            },
            Tab {
                id: 2,
                path: PathBuf::from("/b.pdf"),
                state: TabState::Pending,
            },
            Tab {
                id: 3,
                path: PathBuf::from("/c.pdf"),
                state: TabState::Pending,
            },
        ];
        let mut active = Some(2u64);
        close_tab_by_id(&mut tabs, &mut active, 2);
        assert_eq!(active, Some(3));
        close_tab_by_id(&mut tabs, &mut active, 3);
        assert_eq!(active, Some(1));
    }

    #[test]
    fn restore_tabs_dedupes_and_selects_active() {
        let paths = vec![
            "/tmp/a.pdf".to_string(),
            "/tmp/a.pdf".to_string(),
            "/tmp/b.pdf".to_string(),
        ];
        let (tabs, active_idx) = restored_tabs(&paths, Some("/tmp/b.pdf"));
        assert_eq!(tabs.len(), 2);
        assert_eq!(active_idx, Some(1));
    }
}

impl eframe::App for PdfMateApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_active_reading_state();
        self.persist_tabs_state();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if !self.initial_viewport_set {
            let monitor = ctx.input(|i| i.viewport().monitor_size);
            if let Some(m) = monitor {
                let size = egui::vec2(m.x * 0.75, m.y * 0.75);
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(
                    m.x * 0.125,
                    m.y * 0.125,
                )));
                self.initial_viewport_set = true;
            }
        }
        // Poll events
        self.poll_worker(&ctx);
        // Open documents queued by launch args / macOS open-documents events.
        #[cfg(target_os = "macos")]
        for path in crate::macos_open_docs::take_pending_open_docs() {
            self.status_message = None;
            self.open_or_activate_path(path);
        }
        // Applying the theme clones the whole Style (Arc::make_mut) and can
        // invalidate caches - only do it when the theme actually changed.
        let theme_key = (self.app_state.theme, ctx.system_theme());
        if self.last_theme_applied != Some(theme_key) {
            apply_theme_preference(&ctx, self.app_state.theme, ctx.system_theme());
            self.last_theme_applied = Some(theme_key);
        }
        if let Some(rx) = &self.print_result_rx {
            match rx.try_recv() {
                Ok(result) => {
                    self.status_message = print_status_message(result);
                    self.print_result_rx = None;
                }
                Err(crossbeam_channel::TryRecvError::Empty) => {
                    ctx.request_repaint();
                }
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.status_message =
                        Some("Print failed: background worker disconnected".to_string());
                    self.print_result_rx = None;
                }
            }
        }

        // Top toolbar
        let mut open_clicked = false;
        let mut zoom_in = false;
        let mut zoom_out = false;
        let mut fit_width = false;
        let mut rotate_cw = false;
        let mut retry_failed = false;
        let mut open_recent: Option<String> = None;
        let mut clear_recent = false;
        let mut remove_missing_recent = false;
        let mut search_prev = false;
        let mut search_next = false;
        let mut print_clicked = false;
        let mut properties_clicked = false;
        let mut theme_selected: Option<ThemePreference> = None;
        let mut switch_tab: Option<u64> = None;
        let mut close_tab_id: Option<u64> = None;
        let mut jump_to_page: Option<usize> = None;
        let mut page_first = false;
        let mut page_prev = false;
        let mut page_next = false;
        let mut page_last = false;

        let recent_files: Vec<String> = self
            .app_state
            .recent_files
            .iter()
            .map(|f| f.path.clone())
            .collect();
        let mut dummy_search = String::new();
        let search_status = match self.active_tab().map(|t| &t.state) {
            Some(TabState::Ready(view)) => search_status_text(view),
            _ => String::new(),
        };

        #[cfg(target_os = "macos")]
        {
            if let Some(menu) = &mut self.native_menu {
                let _ = menu.update_recent(&recent_files);
                for action in menu.poll_actions() {
                    match action {
                        crate::ui::macos_menu::NativeMenuAction::Open => open_clicked = true,
                        crate::ui::macos_menu::NativeMenuAction::OpenRecent(path) => {
                            open_recent = Some(path)
                        }
                        crate::ui::macos_menu::NativeMenuAction::ClearRecent => clear_recent = true,
                        crate::ui::macos_menu::NativeMenuAction::RemoveMissingRecent => {
                            remove_missing_recent = true
                        }
                        crate::ui::macos_menu::NativeMenuAction::Print => print_clicked = true,
                        crate::ui::macos_menu::NativeMenuAction::Properties => {
                            properties_clicked = true
                        }
                        crate::ui::macos_menu::NativeMenuAction::CloseTab => {
                            if let Some(id) = self.active_tab_id {
                                close_tab_id = Some(id);
                            }
                        }
                        crate::ui::macos_menu::NativeMenuAction::Quit => {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                }
            }
        }

        let show_in_app_menu = {
            #[cfg(target_os = "macos")]
            {
                self.native_menu.is_none()
            }
            #[cfg(not(target_os = "macos"))]
            {
                true
            }
        };
        if show_in_app_menu {
            egui::Panel::top("menu_bar").show(ui, |ui| {
                egui::MenuBar::new().ui(ui, |ui| {
                    ui.menu_button("文件", |ui| {
                        if ui
                            .add(egui::Button::new("打开..."))
                            .on_hover_cursor(egui::CursorIcon::Default)
                            .clicked()
                        {
                            open_clicked = true;
                            ui.close();
                        }
                        ui.menu_button("最近文件", |ui| {
                            if recent_files.is_empty() {
                                ui.label("无最近文件");
                            } else {
                                for path in &recent_files {
                                    let exists = std::path::Path::new(path).exists();
                                    let display = display_recent_path(path, 96);
                                    let text = if exists {
                                        display
                                    } else {
                                        format!("{display} (缺失)")
                                    };
                                    let btn = egui::Button::new(text)
                                        .wrap_mode(egui::TextWrapMode::Extend);
                                    if ui
                                        .add_enabled(exists, btn)
                                        .on_hover_cursor(egui::CursorIcon::Default)
                                        .on_hover_text(path)
                                        .clicked()
                                    {
                                        open_recent = Some(path.clone());
                                        ui.close();
                                    }
                                }
                                ui.separator();
                                if ui
                                    .add(egui::Button::new("移除缺失文件"))
                                    .on_hover_cursor(egui::CursorIcon::Default)
                                    .clicked()
                                {
                                    remove_missing_recent = true;
                                    ui.close();
                                }
                                if ui
                                    .add(egui::Button::new("清空最近文件"))
                                    .on_hover_cursor(egui::CursorIcon::Default)
                                    .clicked()
                                {
                                    clear_recent = true;
                                    ui.close();
                                }
                            }
                        });
                        ui.separator();
                        let has_doc = matches!(
                            self.active_tab().map(|t| &t.state),
                            Some(TabState::Ready(_))
                        );
                        if ui
                            .add_enabled(has_doc, egui::Button::new("打印..."))
                            .on_hover_cursor(egui::CursorIcon::Default)
                            .clicked()
                        {
                            print_clicked = true;
                            ui.close();
                        }
                        if ui
                            .add_enabled(has_doc, egui::Button::new("属性..."))
                            .on_hover_cursor(egui::CursorIcon::Default)
                            .clicked()
                        {
                            properties_clicked = true;
                            ui.close();
                        }
                        let has_tab = self.active_tab_id.is_some();
                        if ui
                            .add_enabled(has_tab, egui::Button::new("关闭标签页"))
                            .on_hover_cursor(egui::CursorIcon::Default)
                            .clicked()
                        {
                            if let Some(id) = self.active_tab_id {
                                close_tab_id = Some(id);
                            }
                            ui.close();
                        }
                        ui.separator();
                        if ui
                            .add(egui::Button::new("退出"))
                            .on_hover_cursor(egui::CursorIcon::Default)
                            .clicked()
                        {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                            ui.close();
                        }
                    })
                    .response
                    .on_hover_text("文件")
                    .on_hover_cursor(egui::CursorIcon::Default);
                });
            });
        }

        {
            egui::Panel::top("tab_bar")
                .frame(
                    egui::Frame::side_top_panel(&ctx.global_style()).inner_margin(egui::Margin {
                        left: if cfg!(target_os = "macos") { 72 } else { 8 },
                        right: 8,
                        top: 6,
                        bottom: 6,
                    }),
                )
                .show(ui, |ui| {
                    let bar_resp = ui.interact(
                        ui.max_rect(),
                        ui.scope_id().with("tab_bar_drag"),
                        egui::Sense::click_and_drag(),
                    );
                    if bar_resp.drag_started() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }

                    egui::ScrollArea::horizontal().show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let tabs_snapshot: Vec<(u64, String, String, bool)> = self
                                .tabs
                                .iter()
                                .map(|t| {
                                    (
                                        t.id,
                                        tab_title(&t.path),
                                        t.path.display().to_string(),
                                        self.active_tab_id == Some(t.id),
                                    )
                                })
                                .collect();
                            for (id, title, full, active) in tabs_snapshot {
                                let bar_fill = ui.visuals().panel_fill;

                                // Reserve a paint slot so the chip background is
                                // drawn behind the label and close button.
                                let bg_idx = ui.painter().add(egui::Shape::Noop);
                                let mut close_rect = egui::Rect::NOTHING;
                                let inner = ui.horizontal(|ui| {
                                    let text = if active {
                                        egui::RichText::new(&title).strong()
                                    } else {
                                        egui::RichText::new(&title)
                                    };
                                    ui.add(
                                        egui::Label::new(text)
                                            .selectable(false)
                                            .sense(egui::Sense::hover()),
                                    )
                                    .on_hover_text(&full)
                                    .on_hover_cursor(egui::CursorIcon::Default);
                                    let close_resp = icons::sized_icon_button(
                                        ui,
                                        Icon::Close,
                                        egui::vec2(20.0, 18.0),
                                        "关闭",
                                    );
                                    close_rect = close_resp.rect;
                                    if close_resp.clicked() {
                                        close_tab_id = Some(id);
                                    }
                                });
                                let chip_rect = inner.response.rect.expand2(egui::vec2(6.0, 2.0));
                                // Click target excludes the close button so both
                                // stay individually usable.
                                let click_rect = egui::Rect::from_min_max(
                                    egui::pos2(chip_rect.left(), chip_rect.top()),
                                    egui::pos2(
                                        close_rect.left().max(chip_rect.left()),
                                        chip_rect.bottom(),
                                    ),
                                );
                                let chip = ui.interact(
                                    click_rect,
                                    ui.scope_id().with(("tab_chip", id)),
                                    egui::Sense::click(),
                                );
                                let chip_fill = if active {
                                    darken_color(bar_fill, 0.08)
                                } else if chip.hovered() {
                                    ui.visuals().widgets.hovered.bg_fill
                                } else {
                                    egui::Color32::TRANSPARENT
                                };
                                ui.painter().set(
                                    bg_idx,
                                    egui::Shape::Rect(egui::epaint::RectShape::filled(
                                        chip_rect, 4.0, chip_fill,
                                    )),
                                );
                                if chip.clicked() {
                                    switch_tab = Some(id);
                                }
                                ui.separator();
                            }
                        });
                    });
                });
        }

        egui::Panel::bottom("status_bar").show(ui, |ui| {
            let mut dummy_page_input = String::new();
            let theme = self.app_state.theme;
            let action = match self.active_tab_mut().map(|t| &mut t.state) {
                Some(TabState::Ready(view)) => show_bottom_bar(
                    ui,
                    Some((view.current_page + 1, view.page_count)),
                    view.zoom,
                    !view.failed.is_empty(),
                    &mut view.search_input,
                    &search_status,
                    &mut view.page_input,
                    theme,
                ),
                _ => show_bottom_bar(
                    ui,
                    None,
                    1.0,
                    false,
                    &mut dummy_search,
                    &search_status,
                    &mut dummy_page_input,
                    theme,
                ),
            };
            zoom_in = action.zoom_in;
            zoom_out = action.zoom_out;
            fit_width = action.fit_width;
            rotate_cw = action.rotate_cw;
            retry_failed = action.retry_failed;
            search_prev = action.search_prev;
            search_next = action.search_next;
            jump_to_page = action.jump_to_page;
            page_first = action.first_page;
            page_prev = action.prev_page;
            page_next = action.next_page;
            page_last = action.last_page;
            if let Some(pref) = action.theme_selected {
                theme_selected = Some(pref);
            }

            let cmd_i = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::I));
            if cmd_i
                && matches!(
                    self.active_tab().map(|t| &t.state),
                    Some(TabState::Ready(_))
                )
            {
                properties_clicked = true;
            }
            if let Some(pref) = theme_selected {
                self.app_state.theme = pref;
                apply_theme_preference(&ctx, pref, ctx.system_theme());
                self.last_theme_applied = Some((pref, ctx.system_theme()));
                self.persist_app_state();
            }
            if let Some(msg) = &self.status_message {
                ui.colored_label(Color32::YELLOW, msg);
            }
        });

        if let Some(id) = close_tab_id.take() {
            self.close_tab(id);
        }
        if let Some(id) = switch_tab.take() {
            self.switch_to_tab(id);
        }

        let cmd_w = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::W));
        if cmd_w {
            if let Some(id) = self.active_tab_id {
                self.close_tab(id);
            }
        }

        // Ctrl/Cmd + 1..9: switch to the Nth tab. Ctrl/Cmd + Left/Right:
        // switch to the previous/next tab (not while typing in a text field).
        let tab_shortcut = ctx.input(|i| {
            let combo = i.modifiers.command || i.modifiers.ctrl;
            if !combo {
                return TabShortcut::None;
            }
            const NUMBER_KEYS: [(usize, egui::Key); 9] = [
                (1, egui::Key::Num1),
                (2, egui::Key::Num2),
                (3, egui::Key::Num3),
                (4, egui::Key::Num4),
                (5, egui::Key::Num5),
                (6, egui::Key::Num6),
                (7, egui::Key::Num7),
                (8, egui::Key::Num8),
                (9, egui::Key::Num9),
            ];
            for (n, key) in NUMBER_KEYS {
                if i.key_pressed(key) {
                    return TabShortcut::Index(n - 1);
                }
            }
            if i.key_pressed(egui::Key::ArrowLeft) {
                TabShortcut::Left
            } else if i.key_pressed(egui::Key::ArrowRight) {
                TabShortcut::Right
            } else {
                TabShortcut::None
            }
        });
        let typing = ctx.egui_wants_keyboard_input();
        match tab_shortcut {
            TabShortcut::None => {}
            TabShortcut::Index(index) => self.switch_tab_index(index),
            TabShortcut::Left if !typing => {
                let current = self
                    .active_tab_id
                    .and_then(|id| self.tabs.iter().position(|t| t.id == id));
                if let Some(index) = current {
                    self.switch_tab_index(index.saturating_sub(1));
                }
            }
            TabShortcut::Right if !typing => {
                let current = self
                    .active_tab_id
                    .and_then(|id| self.tabs.iter().position(|t| t.id == id));
                if let Some(index) = current {
                    self.switch_tab_index(index + 1);
                }
            }
            _ => {}
        }

        let copy_pressed = ctx.input(|i| {
            (i.modifiers.command && i.key_pressed(egui::Key::C))
                || i.events.iter().any(|e| matches!(e, egui::Event::Copy))
        });
        if copy_pressed && !ctx.egui_wants_keyboard_input() {
            if let Some(TabState::Ready(view)) = self.active_tab().map(|t| &t.state) {
                if let Some(text) = selected_text_for_view(view) {
                    ctx.copy_text(text);
                }
            }
        }

        if open_clicked {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("PDF", &["pdf"])
                .pick_file()
            {
                self.status_message = None;
                self.open_or_activate_path(path);
            }
        }

        if let Some(recent_path) = open_recent {
            let p = PathBuf::from(&recent_path);
            if p.exists() {
                self.status_message = None;
                self.open_or_activate_path(p);
            } else {
                self.app_state.remove_recent(&recent_path);
                self.persist_app_state();
                self.status_message = Some(format!("Recent file missing: {}", recent_path));
            }
        }

        if clear_recent {
            self.app_state.clear_recent();
            self.persist_app_state();
        }

        if remove_missing_recent {
            self.app_state
                .recent_files
                .retain(|f| std::path::Path::new(&f.path).exists());
            self.persist_app_state();
        }

        if retry_failed {
            if let Some(view) = self.active_doc_mut() {
                view.failed.clear();
            }
        }

        if properties_clicked {
            if let Some(view) = self.active_doc_mut() {
                view.properties_open = true;
                if view.properties.is_none() && !view.properties_loading {
                    view.properties_request_id += 1;
                    let request_id = view.properties_request_id;
                    view.properties_loading = true;
                    let _ = view
                        .worker
                        .cmd_tx
                        .send(Command::GetDocumentProperties { request_id });
                }
            }
        }

        if print_clicked {
            if self.print_result_rx.is_some() {
                self.status_message = Some("Print already in progress".to_string());
            } else if let Some(TabState::Ready(view)) = self.active_tab().map(|t| &t.state) {
                let req = crate::print::PrintRequest {
                    path: view.path.clone(),
                    current_page: view.current_page,
                    page_count: view.page_count,
                };
                #[cfg(target_os = "linux")]
                {
                    let (tx, rx) = crossbeam_channel::bounded(1);
                    self.print_result_rx = Some(rx);
                    self.status_message = Some("Printing...".to_string());
                    std::thread::spawn(move || {
                        let result = crate::print::print_document(&req);
                        let _ = tx.send(result);
                    });
                }
                #[cfg(not(target_os = "linux"))]
                {
                    self.status_message = print_status_message(crate::print::print_document(&req));
                }
            }
        }

        if let Some(p) = jump_to_page {
            if let Some(view) = self.active_doc_mut() {
                let p = p.min(view.page_count.saturating_sub(1));
                view.current_page = p;
                view.scroll_to_page = Some(p);
                view.pending_scroll_y = None;
            }
        }

        if page_first || page_prev || page_next || page_last {
            if let Some(view) = self.active_doc_mut() {
                let last = view.page_count.saturating_sub(1);
                let target = if page_first {
                    0
                } else if page_last {
                    last
                } else if page_prev {
                    view.current_page.saturating_sub(1)
                } else {
                    (view.current_page + 1).min(last)
                };
                view.current_page = target;
                view.scroll_to_page = Some(target);
                view.pending_scroll_y = None;
            }
        }

        if search_next || search_prev {
            if let Some(view) = self.active_doc_mut() {
                let input = view.search_input.clone();
                if input.trim().is_empty() {
                    view.active_query = None;
                    view.search_status = SearchStatus::Idle;
                    view.search_total = 0;
                    view.search_truncated = false;
                    view.matches_by_page.clear();
                    view.global_matches.clear();
                    view.current_match = None;
                } else if search_prev {
                    if let Some(idx) =
                        prev_match_index(view.current_match, view.global_matches.len())
                    {
                        view.current_match = Some(idx);
                        let (page_index, match_in_page) = view.global_matches[idx];
                        if let Some(y) = match_scroll_y(view, page_index, match_in_page) {
                            view.pending_scroll_y = Some(y);
                            view.scroll_to_page = None;
                        } else {
                            view.scroll_to_page = Some(page_index);
                        }
                    }
                } else {
                    let has_results = !view.global_matches.is_empty();
                    if should_start_search(view.active_query.as_deref(), &input, has_results) {
                        view.search_id_counter += 1;
                        let search_id = view.search_id_counter;
                        view.active_query = Some(input.clone());
                        view.search_status = SearchStatus::Running;
                        view.search_total = 0;
                        view.search_truncated = false;
                        view.matches_by_page.clear();
                        view.global_matches.clear();
                        view.current_match = None;
                        let _ = view.worker.cmd_tx.send(Command::SearchStart {
                            search_id,
                            query: input,
                        });
                    } else if let Some(idx) =
                        next_match_index(view.current_match, view.global_matches.len())
                    {
                        view.current_match = Some(idx);
                        let (page_index, match_in_page) = view.global_matches[idx];
                        if let Some(y) = match_scroll_y(view, page_index, match_in_page) {
                            view.pending_scroll_y = Some(y);
                            view.scroll_to_page = None;
                        } else {
                            view.scroll_to_page = Some(page_index);
                        }
                    }
                }
            }
        }

        let pointer_pos = ctx.input(|i| i.pointer.hover_pos());
        if zoom_in {
            if let Some(view) = self.active_doc_mut() {
                let z = (view.zoom + ZOOM_STEP).clamp(MIN_ZOOM, MAX_ZOOM);
                set_zoom_anchored(view, z, pointer_pos, Instant::now());
            }
        }
        if zoom_out {
            if let Some(view) = self.active_doc_mut() {
                let z = (view.zoom - ZOOM_STEP).clamp(MIN_ZOOM, MAX_ZOOM);
                set_zoom_anchored(view, z, pointer_pos, Instant::now());
            }
        }
        if rotate_cw {
            if let Some(view) = self.active_doc_mut() {
                abort_current_render(&view.worker);
                view.rotation_degrees = (view.rotation_degrees + 90) % 360;
                view.cache = BitmapLruCache::new(DEFAULT_CACHE_BYTES);
                view.inflight.clear();
                view.failed.clear();
                view.request_id = view.request_id.wrapping_add(1);
                view.layout_cache = None;
            }
        }
        if fit_width {
            if let Some(view) = self.active_doc_mut() {
                if let Some((w, h)) = view.page_sizes_pt.first() {
                    let ew = effective_page_dim(*w, *h, view.rotation_degrees).0;
                    // Fit to 90% of the visible width so wide pages keep a margin.
                    let vw = view
                        .last_viewport
                        .map(|r| r.width())
                        .unwrap_or_else(|| ctx.content_rect().width());
                    let target = (vw * 0.9) / ew.max(1.0);
                    let z = target.clamp(MIN_ZOOM, MAX_ZOOM);
                    log::debug!(
                        "fit_width: viewport_w={:.1} page_w={:.1} target_zoom={:.3}",
                        vw,
                        ew,
                        z
                    );
                    set_zoom_anchored(view, z, pointer_pos, Instant::now());
                }
            }
        }

        let zoom_delta = ctx.input(|i| i.zoom_delta());
        let ctrl_scroll = ctx.input(|i| i.modifiers.ctrl && i.smooth_scroll_delta.y != 0.0);
        let zoom_factor = if (zoom_delta - 1.0).abs() > 0.001 {
            Some(zoom_delta)
        } else if ctrl_scroll {
            let delta = ctx.input(|i| i.smooth_scroll_delta.y);
            let step = (delta / 400.0).clamp(-0.5, 0.5);
            Some((1.0 + step).clamp(0.5, 1.5))
        } else {
            None
        };

        if let Some(factor) = zoom_factor {
            if let Some(view) = self.active_doc_mut() {
                let old_zoom = view.zoom;
                let new_zoom = (view.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
                if (new_zoom - old_zoom).abs() > f32::EPSILON {
                    set_zoom_anchored(view, new_zoom, pointer_pos, Instant::now());
                }
            }
        }

        self.apply_pending_zoom();

        // Main panel
        let mut doc_fatal: Option<String> = None;

        let has_doc = matches!(
            self.active_tab().map(|t| &t.state),
            Some(TabState::Ready(_))
        );
        if has_doc {
            egui::Panel::left("sidebar_rail")
                .resizable(false)
                .exact_size(44.0)
                .show(ui, |ui| {
                    ui.add_space(8.0);
                    let toc_active = self
                        .active_tab()
                        .and_then(|t| match &t.state {
                            TabState::Ready(v) => Some(v.toc_visible),
                            _ => None,
                        })
                        .unwrap_or(false);
                    let (rail_rect, btn) =
                        ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::click());
                    let rail_style = ui.style().interact(&btn);
                    let rail_fill = if toc_active {
                        ui.visuals().selection.bg_fill
                    } else if btn.hovered() {
                        rail_style.weak_bg_fill
                    } else {
                        Color32::TRANSPARENT
                    };
                    ui.painter().rect_filled(rail_rect, 4.0, rail_fill);
                    icons::draw(
                        ui.painter(),
                        Icon::Menu,
                        rail_rect,
                        rail_style.fg_stroke.color,
                    );
                    let btn = btn.on_hover_text("大纲");
                    if btn.clicked() {
                        let now_visible = if let Some(view) = self.active_doc_mut() {
                            view.toc_visible = !view.toc_visible;
                            view.toc_visible
                        } else {
                            false
                        };
                        if now_visible {
                            // Start each unfold at the compact default width instead of
                            // reusing a previously dragged-wide panel.
                            ui.ctx().data_mut(|d| {
                                d.remove::<egui::containers::panel::PanelState>(egui::Id::unique(
                                    "toc_panel",
                                ))
                            });
                        }
                    }
                });

            if let Some(view) = self.active_doc_mut() {
                if view.toc_visible {
                    let active_id = crate::ui::toc::active_toc_id(
                        &view.toc,
                        view.current_page,
                        view.page_count,
                    );
                    egui::Panel::left("toc_panel")
                        .resizable(true)
                        .default_size(300.0)
                        .size_range(300.0..=720.0)
                        .show(ui, |ui| {
                            ui.heading("大纲");
                            ui.separator();
                            if view.toc.is_empty() {
                                ui.label("No outline");
                            } else {
                                egui::ScrollArea::vertical().show(ui, |ui| {
                                    let toc = view.toc.clone();
                                    let page_count = view.page_count;
                                    for node in &toc {
                                        render_toc_node(
                                            ui,
                                            node,
                                            &mut view.toc_expanded,
                                            active_id,
                                            &mut view.scroll_to_page,
                                            page_count,
                                        );
                                    }
                                });
                            }
                        });
                }
            }
        }

        let dark_pages = effective_dark_pages(self.app_state.theme, ctx.system_theme());
        if self.last_dark_pages_effective != Some(dark_pages) {
            if let Some(view) = self.active_doc_mut() {
                for (_, cached) in view.cache.iter_mut() {
                    cached.texture = None;
                }
            }
            self.last_dark_pages_effective = Some(dark_pages);
        }

        let eye_care = effective_eye_care(self.app_state.theme);
        // While any modal dialog is open the user is not interacting with the
        // document: pause idle pre-rendering and relax the repaint cadence.
        let modal_open = self
            .active_doc_mut()
            .is_some_and(|v| v.properties_open || v.open_stamp.is_some() || v.stamp_detail_open);
        if self.last_eye_care_effective != Some(eye_care) {
            if let Some(view) = self.active_doc_mut() {
                for (_, cached) in view.cache.iter_mut() {
                    cached.texture = None;
                }
            }
            self.last_eye_care_effective = Some(eye_care);
        }

        let active_id = self.active_tab_id;
        let active_idx = active_id.and_then(|id| self.tabs.iter().position(|t| t.id == id));
        let canvas_fill = if eye_care {
            EYE_CARE_CANVAS
        } else {
            ctx.global_style().visuals.panel_fill
        };
        let central = egui::CentralPanel::default_margins()
            .frame(egui::Frame::central_panel(&ctx.global_style()).fill(canvas_fill))
            .show(ui, |ui| {
                let Some(idx) = active_idx else {
                    let recent_files: Vec<String> = self
                        .app_state
                        .recent_files
                        .iter()
                        .map(|r| r.path.clone())
                        .collect();
                    let mut open_recent_path: Option<String> = None;
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(48.0);
                            ui.label(
                                egui::RichText::new("打开一个 PDF 开始阅读")
                                    .size(20.0)
                                    .strong(),
                            );
                            ui.add_space(16.0);
                            if ui
                                .add(
                                    egui::Button::new(egui::RichText::new("打开 PDF…").size(15.0))
                                        .min_size(egui::vec2(168.0, 38.0)),
                                )
                                .clicked()
                            {
                                if let Some(path) = rfd::FileDialog::new()
                                    .add_filter("PDF", &["pdf"])
                                    .pick_file()
                                {
                                    self.status_message = None;
                                    self.open_or_activate_path(path);
                                }
                            }

                            if !recent_files.is_empty() {
                                ui.add_space(32.0);
                                let frame_width = ui.available_width().clamp(480.0, 960.0);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(frame_width, 0.0),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        egui::Frame::NONE
                                            .fill(ui.visuals().faint_bg_color)
                                            .stroke(egui::Stroke::new(
                                                1.0,
                                                ui.visuals().widgets.noninteractive.bg_stroke.color,
                                            ))
                                            .corner_radius(egui::CornerRadius::same(10))
                                            .inner_margin(egui::Margin::symmetric(16, 14))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    egui::RichText::new("最近打开")
                                                        .size(13.0)
                                                        .strong()
                                                        .color(ui.visuals().weak_text_color()),
                                                );
                                                ui.add_space(8.0);
                                                let max_chars = ((frame_width - 48.0) / 7.0)
                                                    .clamp(28.0, 180.0)
                                                    as usize;
                                                for (i, path) in recent_files.iter().enumerate() {
                                                    let exists =
                                                        std::path::Path::new(path).exists();
                                                    let display =
                                                        display_recent_path(path, max_chars);
                                                    let text = if exists {
                                                        display
                                                    } else {
                                                        format!("{display} (缺失)")
                                                    };
                                                    let text_color = if exists {
                                                        ui.visuals().text_color()
                                                    } else {
                                                        ui.visuals().weak_text_color()
                                                    };
                                                    let row_w = (frame_width - 32.0).max(200.0);
                                                    let (rect, resp) = ui.allocate_exact_size(
                                                        egui::vec2(row_w, 30.0),
                                                        if exists {
                                                            egui::Sense::click()
                                                        } else {
                                                            egui::Sense::hover()
                                                        },
                                                    );
                                                    let painter = ui.painter().with_clip_rect(rect);
                                                    if resp.hovered() && exists {
                                                        painter.rect_filled(
                                                            rect,
                                                            egui::CornerRadius::same(6),
                                                            ui.visuals()
                                                                .widgets
                                                                .hovered
                                                                .weak_bg_fill,
                                                        );
                                                    }
                                                    let font = egui::FontId::proportional(13.0);
                                                    let galley = painter.layout_no_wrap(
                                                        text.clone(),
                                                        font,
                                                        text_color,
                                                    );
                                                    let text_pos = egui::pos2(
                                                        rect.left() + 10.0,
                                                        rect.center().y - galley.size().y / 2.0,
                                                    );
                                                    painter.galley(text_pos, galley, text_color);
                                                    if resp.clicked() {
                                                        open_recent_path = Some(path.clone());
                                                    }
                                                    let hover = if exists {
                                                        path.clone()
                                                    } else {
                                                        format!("{path}（文件不存在）")
                                                    };
                                                    resp.on_hover_text(hover);
                                                    if i + 1 < recent_files.len() {
                                                        ui.add_space(2.0);
                                                    }
                                                }
                                            });
                                    },
                                );
                            }
                        });
                    });
                    if let Some(path) = open_recent_path {
                        let p = PathBuf::from(&path);
                        if p.is_file() {
                            self.status_message = None;
                            self.open_or_activate_path(p);
                        } else {
                            self.app_state.remove_recent(&path);
                            self.status_message = Some(format!("Recent file missing: {path}"));
                        }
                    }
                    return;
                };
                let tab_path = self.tabs[idx].path.display().to_string();
                let mut password_submit: Option<String> = None;
                match &mut self.tabs[idx].state {
                    TabState::Pending | TabState::Opening { .. } => {
                        ui.centered_and_justified(|ui| {
                            ui.label(format!("Opening {}...", tab_path));
                        });
                    }
                    TabState::PasswordPrompt {
                        input, was_wrong, ..
                    } => {
                        let wrong = *was_wrong;
                        ui.centered_and_justified(|ui| {
                            ui.vertical_centered(|ui| {
                                ui.add_space(40.0);
                                ui.label(format!("Password required: {tab_path}"));
                                if wrong {
                                    ui.colored_label(
                                        Color32::RED,
                                        "Incorrect password, try again.",
                                    );
                                }
                                let resp = ui.add(
                                    egui::TextEdit::singleline(input)
                                        .password(true)
                                        .hint_text("Password")
                                        .desired_width(260.0),
                                );
                                let submitted = resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                let btn = ui.button("Open");
                                if submitted || btn.clicked() {
                                    password_submit = Some(input.clone());
                                }
                                if !resp.has_focus() && !resp.lost_focus() {
                                    resp.request_focus();
                                }
                            });
                        });
                    }
                    TabState::Error { message } => {
                        ui.centered_and_justified(|ui| {
                            ui.colored_label(Color32::RED, format!("Error: {message}"));
                        });
                    }
                    TabState::Ready(view) => {
                        doc_fatal =
                            render_doc(ui, view, dark_pages, eye_care, active_id.unwrap_or(0));
                        if let Some(msg) = view.status_notice.take() {
                            self.status_message = Some(msg);
                        }
                    }
                }
                if let Some(pw) = password_submit {
                    let state = std::mem::replace(&mut self.tabs[idx].state, TabState::Pending);
                    if let TabState::PasswordPrompt { worker, path, .. } = state {
                        let _ = worker.cmd_tx.send(Command::Open {
                            path,
                            password: Some(pw),
                        });
                        self.tabs[idx].state = TabState::Opening { worker };
                    } else {
                        self.tabs[idx].state = state;
                    }
                }
            });

        if let Some(view) = self.active_doc_mut() {
            view.last_viewport = Some(central.response.rect);
            render_properties_modal(&ctx, view);
            render_stamp_modal(&ctx, view);
        }

        if let Some(message) = doc_fatal {
            if let Some(id) = self.active_tab_id {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                    tab.state = TabState::Error { message };
                }
            }
        }

        let busy = self.active_doc_mut().is_some_and(|view| {
            !view.inflight.is_empty()
                || !view.text_inflight.is_empty()
                || !view.link_inflight.is_empty()
                || !view.stamp_inflight.is_empty()
                || view.pending_zoom.is_some()
                || matches!(view.search_status, SearchStatus::Running)
        });
        if busy {
            // A modal is open: background page renders don't need 16ms repaints.
            if modal_open {
                ctx.request_repaint_after(Duration::from_millis(100));
            } else {
                ctx.request_repaint_after(Duration::from_millis(16));
            }
        } else {
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        // Diagnostic: what is driving the repaints? (throttled to 1/s)
        let causes = ctx.repaint_causes();
        if !causes.is_empty()
            && self
                .last_repaint_cause_log
                .map(|t| t.elapsed() >= Duration::from_secs(1))
                .unwrap_or(true)
        {
            log::debug!("repaint causes: {:?}", causes);
            self.last_repaint_cause_log = Some(Instant::now());
        }
    }
}

fn render_properties_modal(ctx: &egui::Context, view: &mut DocView) {
    if !view.properties_open {
        return;
    }

    // egui 0.38 Modal: window + backdrop blocking (same layer caveat as the
    // cert modal: move by position, not layer transform).
    let modal_id = egui::Id::unique("properties_modal");
    let screen = ctx.content_rect();
    let pos = view
        .properties_modal_pos
        .unwrap_or_else(|| screen.center() - egui::vec2(280.0, 200.0));
    let mut close = false;
    let margins = egui::Frame::popup(&ctx.global_style())
        .total_margin()
        .sum()
        .x;
    egui::Modal::new(modal_id)
        .backdrop_color(Color32::from_black_alpha(96))
        .area(
            egui::Area::new(modal_id)
                .kind(egui::UiKind::Modal)
                .order(egui::Order::Foreground)
                .sense(egui::Sense::hover())
                .interactable(true)
                .current_pos(pos),
        )
        .show(ctx, |ui| {
            ui.set_min_width(560.0 - margins);
            // Title bar: draggable strip with title + close button.
            let header = ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Document Properties")
                        .heading()
                        .strong(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icons::icon_button(ui, Icon::Close, "关闭").clicked() {
                        close = true;
                    }
                });
            });
            let mut header_rect = header
                .response
                .rect
                .expand2(egui::vec2(0.0, 8.0))
                .intersect(ui.max_rect());
            header_rect.max.x -= 44.0;
            let drag = ui.interact(
                header_rect,
                egui::Id::unique("properties_modal_drag"),
                egui::Sense::drag(),
            );
            if drag.dragged() {
                view.properties_modal_pos = Some(pos + drag.drag_delta());
            }
            ui.separator();
            if view.properties_loading {
                ui.label("Loading properties...");
                return;
            }

            let props = view.properties.clone();
            let file_size = std::fs::metadata(&view.path)
                .ok()
                .map(|m| format_file_size(m.len()))
                .unwrap_or_else(|| "-".to_string());
            let page_count = view.page_count.to_string();
            let file_path = view.path.display().to_string();

            let rows: Vec<(&str, String)> = if let Some(p) = props {
                vec![
                    ("Title", display_meta_value(&p.title)),
                    ("Author", display_meta_value(&p.author)),
                    ("Subject", display_meta_value(&p.subject)),
                    ("Keywords", display_meta_value(&p.keywords)),
                    ("Creator", display_meta_value(&p.creator)),
                    ("Producer", display_meta_value(&p.producer)),
                    ("Created", display_meta_value(&p.creation_date)),
                    ("Modified", display_meta_value(&p.mod_date)),
                    ("Format", display_meta_value(&p.format)),
                    ("Encryption", display_meta_value(&p.encryption)),
                    ("Pages", page_count),
                    ("File path", file_path),
                    ("File size", file_size),
                ]
            } else {
                vec![
                    ("Pages", page_count),
                    ("File path", file_path),
                    ("File size", file_size),
                    ("Status", "Properties unavailable".to_string()),
                ]
            };

            egui::Grid::new("document_properties_grid")
                .num_columns(2)
                .spacing([16.0, 8.0])
                .striped(true)
                .show(ui, |ui| {
                    for (k, v) in rows {
                        ui.label(egui::RichText::new(k).strong());
                        ui.add(egui::Label::new(v).wrap());
                        ui.end_row();
                    }
                });

            ui.add_space(8.0);
        });

    let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    if close || esc {
        view.properties_open = false;
    }
}

fn render_stamp_modal(ctx: &egui::Context, view: &mut DocView) {
    let Some(stamp) = view.open_stamp.clone() else {
        return;
    };
    // egui 0.38 Modal: window + backdrop that blocks all input to the rest
    // of the UI. The backdrop lives in the same layer as the window, so the
    // window is moved by changing its position (NOT the layer transform,
    // which would drag the backdrop along with it).
    let modal_id = egui::Id::unique("stamp_info_modal");
    let screen = ctx.content_rect();
    let pos = view
        .cert_modal_pos
        .unwrap_or_else(|| screen.center() - egui::vec2(340.0, 200.0));
    let mut close = false;
    let margins = egui::Frame::popup(&ctx.global_style())
        .total_margin()
        .sum()
        .x;
    // Format the certificate text once per stamp; re-running this every
    // frame re-allocates a large string and defeats the galley cache.
    if view.cert_detail_text.is_none() {
        view.cert_detail_text = Some(if stamp.cert_detail.trim().is_empty() {
            "未能解析证书详情（可能缺少 openssl 或签名内容为空）".to_string()
        } else {
            format_cert_detail_for_display(&stamp.cert_detail)
        });
    }
    let detail_text = view.cert_detail_text.clone().unwrap_or_default();
    egui::Modal::new(modal_id)
        .backdrop_color(Color32::from_black_alpha(96))
        .area(
            egui::Area::new(modal_id)
                .kind(egui::UiKind::Modal)
                .order(egui::Order::Foreground)
                .sense(egui::Sense::hover())
                .interactable(true)
                .current_pos(pos),
        )
        .show(ctx, |ui| {
            ui.set_min_width(680.0 - margins);
            // Title bar: draggable strip with title + close button.
            let header = ui.horizontal(|ui| {
                ui.label(egui::RichText::new("证书信息").heading().strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icons::icon_button(ui, Icon::Close, "关闭").clicked() {
                        close = true;
                    }
                });
            });
            // Dragging the header strip moves the modal. The strip excludes
            // the close-button region so the button keeps its clicks/cursor.
            let mut header_rect = header
                .response
                .rect
                .expand2(egui::vec2(0.0, 8.0))
                .intersect(ui.max_rect());
            header_rect.max.x -= 44.0;
            let drag = ui.interact(
                header_rect,
                egui::Id::unique("stamp_modal_drag"),
                egui::Sense::drag(),
            );
            if drag.dragged() {
                view.cert_modal_pos = Some(pos + drag.drag_delta());
            }
            ui.separator();
            // Make selectable labels match the page selection look.
            // egui's label selection paints `selection.bg_fill` over the text
            // after halving it in LINEAR space (rgb and alpha), so
            // pre-compensate with 2x values (premultiplied, stored as-is).
            let dark_mode = ui.visuals().dark_mode;
            ui.style_mut().visuals.selection.bg_fill = if dark_mode {
                Color32::from_rgba_premultiplied(55, 60, 65, 230)
            } else {
                Color32::from_rgba_premultiplied(94, 113, 141, 204)
            };
            egui::Grid::new("stamp_info_grid")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .striped(true)
                .show(ui, |ui| {
                    let validity_period =
                        if stamp.cert_valid_from.is_empty() && stamp.cert_valid_to.is_empty() {
                            "-".to_string()
                        } else {
                            format!(
                                "{}  ~  {}",
                                format_cert_date(&stamp.cert_valid_from),
                                format_cert_date(&stamp.cert_valid_to)
                            )
                        };
                    let signer = if !stamp.cert_subject.is_empty() {
                        stamp.cert_subject.clone()
                    } else {
                        display_meta_value(&stamp.signer)
                    };
                    let rows: Vec<(&str, String)> = vec![
                        ("签名者", signer),
                        ("颁发机构", display_meta_value(&stamp.cert_issuer)),
                        ("有效期", validity_period),
                        ("有效性", display_meta_value(&stamp.validity)),
                        ("签名时间", format_cert_date(&stamp.date)),
                    ];
                    for (label, value) in rows {
                        ui.label(label);
                        ui.add(egui::Label::new(value).wrap().selectable(true));
                        ui.end_row();
                    }
                });
            ui.add_space(8.0);
            let collapsing = egui::CollapsingHeader::new(egui::WidgetText::from("查看证书"))
                .default_open(view.stamp_detail_open)
                .show(ui, |ui| {
                    // Custom read-only view: selection is painted behind the
                    // text so the highlight changes the background only.
                    // VisibleAlways keeps the content width constant so the
                    // text layout (galley) stays cached while scrolling.
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .scroll_bar_visibility(
                            egui::containers::scroll_area::ScrollBarVisibility::AlwaysVisible,
                        )
                        .min_scrolled_height(400.0)
                        .max_height(400.0)
                        .show(ui, |ui| {
                            render_selectable_text_view(ui, &detail_text, view);
                        });
                });
            // Track section state; dropping the section drops the selection.
            view.stamp_detail_open = collapsing.openness > 0.5;
            if collapsing.header_response.clicked() {
                view.cert_detail_selection = None;
            }
        });
    // Diagnostic: report the modal width whenever it changes.
    if let Some(r) = ctx.memory(|m| m.area_rect(egui::Id::unique("stamp_info_modal"))) {
        let msg = format!(
            "cert info window: width={:.1} expanded={}",
            r.width(),
            view.stamp_detail_open
        );
        if view.last_info_width_log.as_deref() != Some(msg.as_str()) {
            log::debug!("{}", msg);
            view.last_info_width_log = Some(msg);
        }
    }

    // Outside clicks are absorbed by the backdrop (modal stays open, per
    // requirement); close via the header button or Escape.
    let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    if close || esc {
        view.open_stamp = None;
        view.stamp_detail_open = false;
        view.cert_detail_selection = None;
        view.cert_detail_text = None;
    }
}

/// Read-only monospace text view whose selection highlight is painted
/// behind the glyphs, so selecting text never changes the text color.
/// Selection is stored as (anchor, focus) char indices in `view`.
fn render_selectable_text_view(ui: &mut egui::Ui, text: &str, view: &mut DocView) {
    let font_id = egui::FontSelection::Style(egui::TextStyle::Monospace).resolve(ui.style());
    let text_color = ui.visuals().text_color();
    let wrap_width = ui.available_width();
    let job = egui::text::LayoutJob::simple(text.to_string(), font_id, text_color, wrap_width);
    let galley = ui.fonts_mut(|f| f.layout_job(job));

    let char_count = text.chars().count();
    let (mut sel_anchor, mut sel_focus) = view.cert_detail_selection.unwrap_or((0, 0));
    sel_anchor = sel_anchor.min(char_count);
    sel_focus = sel_focus.min(char_count);

    let (rect, response) = ui.allocate_exact_size(galley.size(), egui::Sense::click_and_drag());
    let response = response.on_hover_cursor(egui::CursorIcon::Text);

    if response.drag_started() || response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            let c = galley.cursor_from_pos(pos - rect.min).index.0;
            let c = c.min(char_count);
            sel_anchor = c;
            sel_focus = c;
        }
    } else if response.dragged() {
        if let Some(pos) = response.interact_pointer_pos() {
            sel_focus = galley.cursor_from_pos(pos - rect.min).index.0;
            sel_focus = sel_focus.min(char_count);
        }
    }
    view.cert_detail_selection = Some((sel_anchor, sel_focus));

    // Copy support while this modal is on screen.
    let copy_requested = ui.input(|i| {
        i.events.iter().any(|e| matches!(e, egui::Event::Copy))
            || (i.key_pressed(egui::Key::C) && i.modifiers.command)
    });
    if copy_requested && sel_anchor != sel_focus {
        let (start, end) = (sel_anchor.min(sel_focus), sel_anchor.max(sel_focus));
        let selected: String = text
            .chars()
            .skip(start)
            .take(end.saturating_sub(start))
            .collect();
        ui.ctx().copy_text(selected);
    }

    // Selection rects painted AFTER the galley, exactly like the page
    // selection: the translucent highlight also overlays the glyphs so the
    // look matches the document view.
    //
    // IMPORTANT: build the color with `from_rgba_premultiplied` (sRGB-space
    // premultiply, stored as-is) to match the page GL highlight, which feeds
    // `r/255*a` straight into a ONE/ONE_MINUS_SRC_ALPHA blend.
    // `from_rgba_unmultiplied` would premultiply in LINEAR space and render
    // visibly darker.
    let dark_mode = ui.visuals().dark_mode;
    let highlight = if dark_mode {
        // (85,90,100) * 0.45
        Color32::from_rgba_premultiplied(38, 41, 45, 115)
    } else {
        // (168,203,255) * 0.40
        Color32::from_rgba_premultiplied(67, 81, 102, 102)
    };
    if sel_anchor != sel_focus {
        let msg = format!("dark_mode={} color={:?}", dark_mode, highlight);
        if view.last_cert_hl_log.as_deref() != Some(msg.as_str()) {
            log::debug!("cert selection highlight: {}", msg);
            view.last_cert_hl_log = Some(msg);
        }
    }
    ui.painter().galley(rect.min, galley.clone(), text_color);
    if sel_anchor != sel_focus {
        let (start, end) = (sel_anchor.min(sel_focus), sel_anchor.max(sel_focus));
        let min = galley.layout_from_cursor(egui::text::CCursor {
            index: start.into(),
            prefer_next_row: true,
        });
        let max = galley.layout_from_cursor(egui::text::CCursor {
            index: end.into(),
            prefer_next_row: true,
        });
        for ri in min.row..=max.row {
            let Some(row) = galley.rows.get(ri) else {
                continue;
            };
            let left = if ri == min.row {
                row.x_offset(min.column)
            } else {
                row.rect().left()
            };
            let right = if ri == max.row {
                let newline_size = if row.ends_with_newline {
                    row.rect().height() / 2.0
                } else {
                    0.0
                };
                row.x_offset(max.column) + newline_size
            } else {
                let newline_size = if row.ends_with_newline {
                    row.rect().height() / 2.0
                } else {
                    0.0
                };
                row.rect().right() + newline_size
            };
            let r = Rect::from_min_max(
                rect.min + egui::vec2(left, row.min_y()),
                rect.min + egui::vec2(right, row.max_y()),
            );
            ui.painter().rect_filled(r, 0.0, highlight);
        }
    }
}

fn format_cert_detail_for_display(text: &str) -> String {
    text.lines()
        .map(|line| {
            // Clean common openssl printable artifacts: leading ".." before readable text.
            if let Some((k, v)) = line.split_once(':') {
                let vs = v.trim_start();
                if let Some(stripped) = vs.strip_prefix("..") {
                    if !stripped.is_empty()
                        && stripped
                            .chars()
                            .all(|c| !c.is_control() || c == '\n' || c == '\t')
                    {
                        return format!("{k}: {}", stripped);
                    }
                }
            }
            line.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn display_meta_value(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        "-".to_string()
    } else {
        trimmed.to_string()
    }
}

fn format_cert_date(s: &str) -> String {
    let s = s.trim();
    if s.is_empty() {
        return "-".to_string();
    }
    if let Some(formatted) = format_pdf_date(s) {
        return formatted;
    }
    if let Some(formatted) = format_openssl_date(s) {
        return formatted;
    }
    s.to_string()
}

fn format_pdf_date(s: &str) -> Option<String> {
    let s = s.strip_prefix("D:").unwrap_or(s);
    // YYYYMMDDHHmmSS[+/-HH'mm'|Z]
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.len() < 8 {
        return None;
    }
    let y = &digits[0..4];
    let mo = &digits[4..6];
    let d = &digits[6..8];
    let hh = digits.get(8..10).unwrap_or("00");
    let mm = digits.get(10..12).unwrap_or("00");
    let ss = digits.get(12..14).unwrap_or("00");
    let rest = &s[digits.len()..];
    let tz = rest
        .replace('\'', "")
        .replace('Z', "+00:00")
        .trim()
        .to_string();
    let tz = if tz.is_empty() {
        String::new()
    } else if tz.starts_with('+') || tz.starts_with('-') {
        if tz.len() == 5 {
            format!(" {}:{}", &tz[0..3], &tz[3..5])
        } else {
            format!(" {tz}")
        }
    } else {
        format!(" {tz}")
    };
    Some(format!("{y}-{mo}-{d} {hh}:{mm}:{ss}{tz}"))
}

fn format_openssl_date(s: &str) -> Option<String> {
    // "Dec 22 15:59:59 2026 GMT"
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() < 5 {
        return None;
    }
    let (mon, day, time, year, tz) = if parts.len() == 5 {
        (parts[0], parts[1], parts[2], parts[3], "")
    } else {
        (parts[0], parts[1], parts[2], parts[3], parts[4])
    };
    let month = match mon {
        "Jan" => "01",
        "Feb" => "02",
        "Mar" => "03",
        "Apr" => "04",
        "May" => "05",
        "Jun" => "06",
        "Jul" => "07",
        "Aug" => "08",
        "Sep" => "09",
        "Oct" => "10",
        "Nov" => "11",
        "Dec" => "12",
        _ => return None,
    };
    if year.len() != 4 || !year.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let day = format!("{:0>2}", day);
    let tz = if tz.is_empty() {
        "".to_string()
    } else {
        format!(" {tz}")
    };
    Some(format!("{year}-{month}-{day} {time}{tz}"))
}

fn effective_dark_mode(pref: ThemePreference, _system_theme: Option<egui::Theme>) -> bool {
    match pref {
        ThemePreference::Dark => true,
        ThemePreference::Light | ThemePreference::EyeCare => false,
    }
}

/// 护眼模式：仅当用户显式选择护眼主题时启用。
fn effective_eye_care(pref: ThemePreference) -> bool {
    pref == ThemePreference::EyeCare
}

fn apply_theme_preference(
    ctx: &egui::Context,
    pref: ThemePreference,
    system_theme: Option<egui::Theme>,
) {
    let mut visuals = if effective_dark_mode(pref, system_theme) {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    if effective_eye_care(pref) {
        let canvas = EYE_CARE_CANVAS;
        let border = Color32::from_rgb(224, 214, 170);
        visuals.panel_fill = canvas;
        visuals.window_fill = canvas;
        visuals.extreme_bg_color = Color32::from_rgb(246, 239, 204);
        visuals.faint_bg_color = Color32::from_rgb(240, 232, 196);
        visuals.code.bg_color = canvas;
        visuals.window_stroke = egui::Stroke::new(1.0_f32, border);
        visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, border);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(238, 230, 192);
        visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(238, 230, 192);
        visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(232, 223, 182);
        visuals.widgets.active.weak_bg_fill = Color32::from_rgb(226, 216, 172);
    }
    // Uniform arrow cursor on interactive widgets; I-beam stays limited to
    // selectable document text and text inputs (egui sets those itself).
    visuals.interact_cursor = Some(egui::CursorIcon::Default);
    ctx.set_theme(if effective_dark_mode(pref, system_theme) {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    ctx.set_visuals(visuals);
    ctx.all_styles_mut(|style| {
        style.interaction.selectable_labels = false;
        style.interaction.multi_widget_text_select = false;
    });
}

fn effective_dark_pages(theme_pref: ThemePreference, system_theme: Option<egui::Theme>) -> bool {
    effective_dark_mode(theme_pref, system_theme)
}

/// 护眼模式页面底色（画布背景）。
const EYE_CARE_CANVAS: Color32 = Color32::from_rgb(251, 245, 214);

/// 护眼模式：把页面位图的白色背景调成淡黄色（深色文字基本不受影响）。
fn apply_eye_care_to_rgba(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        px[1] = ((px[1] as u32 * 248) / 255) as u8; // G 略降
        px[2] = ((px[2] as u32 * 214) / 255) as u8; // B 明显降低 → 淡黄
    }
}

fn apply_dark_pages_to_rgba(rgba: &mut [u8]) {
    const DARK_FLOOR: f32 = 40.0 / 255.0;
    const LIGHT_CEIL: f32 = 230.0 / 255.0;
    for px in rgba.as_chunks_mut::<4>().0 {
        // invert
        let r = 255u8.saturating_sub(px[0]);
        let g = 255u8.saturating_sub(px[1]);
        let b = 255u8.saturating_sub(px[2]);
        // hue rotate 180deg and remap luminance to dark-gray range
        let (h, s, l) = rgb_to_hsl(r, g, b);
        let h = (h + 0.5) % 1.0;
        let l = DARK_FLOOR + l * (LIGHT_CEIL - DARK_FLOOR);
        let (nr, ng, nb) = hsl_to_rgb(h, s, l);
        px[0] = nr;
        px[1] = ng;
        px[2] = nb;
        // alpha unchanged
    }
}

/// Darken a color by reducing its HSL lightness by `amount` (0.0..=1.0).
fn darken_color(color: Color32, amount: f32) -> Color32 {
    let (h, s, l) = rgb_to_hsl(color.r(), color.g(), color.b());
    let (r, g, b) = hsl_to_rgb(h, s, (l - amount).max(0.0));
    Color32::from_rgb(r, g, b)
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let l = (max + min) / 2.0;
    if (max - min).abs() < f32::EPSILON {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if (max - rf).abs() < f32::EPSILON {
        ((gf - bf) / d + if gf < bf { 6.0 } else { 0.0 }) / 6.0
    } else if (max - gf).abs() < f32::EPSILON {
        ((bf - rf) / d + 2.0) / 6.0
    } else {
        ((rf - gf) / d + 4.0) / 6.0
    };
    (h, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    if s.abs() < f32::EPSILON {
        let v = (l * 255.0).round().clamp(0.0, 255.0) as u8;
        return (v, v, v);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let r = hue_to_rgb(p, q, h + 1.0 / 3.0);
    let g = hue_to_rgb(p, q, h);
    let b = hue_to_rgb(p, q, h - 1.0 / 3.0);
    (
        (r * 255.0).round().clamp(0.0, 255.0) as u8,
        (g * 255.0).round().clamp(0.0, 255.0) as u8,
        (b * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        return p + (q - p) * 6.0 * t;
    }
    if t < 1.0 / 2.0 {
        return q;
    }
    if t < 2.0 / 3.0 {
        return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
    }
    p
}

fn format_file_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.2} MB", b / MB)
    } else if b >= KB {
        format!("{:.2} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn render_toc_node(
    ui: &mut egui::Ui,
    node: &crate::engine::toc::TocNode,
    expanded: &mut HashSet<u32>,
    active_id: Option<u32>,
    scroll_to_page: &mut Option<usize>,
    page_count: usize,
) {
    let is_active = active_id == Some(node.id);
    let has_children = !node.children.is_empty();
    let is_expanded = expanded.contains(&node.id);
    let jumpable_page = node.page_index.filter(|p| *p < page_count);

    ui.horizontal(|ui| {
        if has_children {
            let icon = if is_expanded {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            if icons::sized_icon_button(ui, icon, egui::vec2(20.0, 18.0), "展开/折叠").clicked()
            {
                if is_expanded {
                    expanded.remove(&node.id);
                } else {
                    expanded.insert(node.id);
                }
            }
        } else {
            ui.add_space(18.0);
        }

        let label = if is_active {
            egui::RichText::new(&node.title).strong()
        } else {
            egui::RichText::new(&node.title)
        };

        let response = if jumpable_page.is_some() {
            ui.selectable_label(is_active, label)
        } else {
            ui.add_enabled(false, egui::Button::selectable(is_active, label))
        };
        let response = response.on_hover_cursor(egui::CursorIcon::Default);
        if response.clicked() {
            if let Some(page) = jumpable_page {
                *scroll_to_page = Some(page);
            }
        }
    });

    if has_children && expanded.contains(&node.id) {
        ui.indent(("toc-children", node.id), |ui| {
            for child in &node.children {
                render_toc_node(ui, child, expanded, active_id, scroll_to_page, page_count);
            }
        });
    }
}

/// Create the GPU texture for a cached page bitmap, applying the current
/// theme transform (dark pages / eye care) to the RGBA first.
fn make_page_texture(
    ctx: &egui::Context,
    key: RenderKey,
    cached: &CachedBitmap,
    dark_pages: bool,
    eye_care: bool,
) -> TextureHandle {
    let mut rgba = cached.rgba.clone();
    if dark_pages {
        apply_dark_pages_to_rgba(&mut rgba);
    } else if eye_care {
        apply_eye_care_to_rgba(&mut rgba);
    }
    let image =
        ColorImage::from_rgba_unmultiplied([cached.width as usize, cached.height as usize], &rgba);
    ctx.load_texture(
        format!(
            "page-{}-{}-{}-{}",
            key.page_index, key.scale_bucket, key.rotation_degrees, key.dpr_bucket
        ),
        image,
        TextureOptions::LINEAR,
    )
}

fn render_doc(
    ui: &mut egui::Ui,
    view: &mut DocView,
    dark_pages: bool,
    eye_care: bool,
    tab_id: u64,
) -> Option<String> {
    let anchor = view.zoom_anchor.take();
    let h_id = scroll_area_state_id(ui, ("doc_scroll_h", tab_id));
    let h_offset_before = egui::scroll_area::State::load(ui.ctx(), h_id)
        .map(|state| state.unclamped_offset().x)
        .unwrap_or(0.0);
    let viewport_h = ui.clip_rect();

    // Clamp horizontal scroll so the page edges stay within the viewport.
    let max_page_w = view
        .page_sizes_pt
        .iter()
        .map(|(w, h)| effective_page_dim(*w, *h, view.rotation_degrees).0 * view.zoom)
        .fold(0.0f32, f32::max);
    let max_x = (max_page_w - viewport_h.width()).max(0.0);

    let mut target_h = h_offset_before;
    if let Some(anchor) = anchor {
        let ratio = view.zoom / anchor.old_zoom;
        if anchor.anchor == ZoomAnchorMode::Pointer {
            let cursor_x = anchor.pointer_pos.x - viewport_h.left();
            if (0.0..=viewport_h.width()).contains(&cursor_x) {
                target_h = anchored_scroll_y(target_h, cursor_x, ratio).max(0.0);
            }
        } else {
            // Center mode: horizontally anchor at the current page's mid
            // line, so a wide page keeps its own middle column stable while
            // zooming via the status bar buttons. When pages fit, the clamp
            // resets this to 0.
            let (upw, uph) = view
                .page_sizes_pt
                .get(view.current_page)
                .copied()
                .unwrap_or((595.0, 842.0));
            let (ew_pt, _eh_pt) = effective_page_dim(upw, uph, view.rotation_degrees);
            let w_old = ew_pt * anchor.old_zoom;
            let content_w_old = viewport_h.width().max(w_old);
            let page_center_old = ((content_w_old - w_old) / 2.0).max(0.0) + w_old / 2.0;
            let cursor_x = page_center_old - target_h;
            target_h = anchored_scroll_y(target_h, cursor_x, ratio).max(0.0);
        }
    }
    let h_offset = target_h.clamp(0.0, max_x);

    let mut fatal: Option<String> = None;
    // Horizontal panning without a visible scrollbar: pages wider than the
    // viewport can still be panned with wheel/trackpad, but no horizontal bar
    // is drawn and nothing scrolls when pages fit. The vertical area is the
    // inner one so `scroll_to_rect` keeps driving vertical jumps.
    egui::ScrollArea::horizontal()
        .id_salt(("doc_scroll_h", tab_id))
        .animated(false)
        .auto_shrink([false, false])
        .horizontal_scroll_offset(h_offset)
        .scroll_bar_visibility(egui::containers::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            // The vertical area derives its state id from THIS Ui (the outer
            // area's content Ui), so its y anchor must be applied here, right
            // before it is shown.
            let mut v_offset = None;
            if let Some(anchor) = anchor {
                let viewport = ui.clip_rect();
                let ratio = view.zoom / anchor.old_zoom;
                let v_id = scroll_area_state_id(ui, ("doc_scroll_v", tab_id));
                let v_state = egui::scroll_area::State::load(ui.ctx(), v_id).unwrap_or_default();
                let current_y = v_state.unclamped_offset().y;
                let new_y = if anchor.anchor == ZoomAnchorMode::Pointer {
                    let cursor_y = anchor.pointer_pos.y - viewport.top();
                    if (0.0..=viewport.height()).contains(&cursor_y) {
                        anchored_scroll_y(current_y, cursor_y, ratio)
                    } else {
                        current_y
                    }
                } else {
                    // Center mode: keep the content point at the viewport
                    // center stationary, same math as pointer anchoring with
                    // cursor = h/2: new_off = r*off + (r-1)*h/2.
                    let half = viewport.height() / 2.0;
                    anchored_scroll_y(current_y, half, ratio)
                };
                log::debug!(
                    "anchor applied: mode={:?} ratio={:.3} offset->{:.1} (clip h={:.1})",
                    anchor.anchor,
                    ratio,
                    new_y,
                    viewport.height()
                );
                v_offset = Some(new_y);
            }
            let mut v_scroll = egui::ScrollArea::vertical()
                .id_salt(("doc_scroll_v", tab_id))
                .animated(false)
                .auto_shrink([false, false]);
            if let Some(y) = v_offset {
                v_scroll = v_scroll.vertical_scroll_offset(y);
            }
            v_scroll.show(ui, |ui| {
                fatal = render_doc_content(ui, view, dark_pages, eye_care);
            });
        });
    fatal
}

fn render_doc_content(
    ui: &mut egui::Ui,
    view: &mut DocView,
    dark_pages: bool,
    eye_care: bool,
) -> Option<String> {
    let mut fatal: Option<String> = None;
    {
        let zoom = view.zoom;
        let page_gap = PAGE_GAP_PT * zoom;
        let (page_heights_screen, tops, total_h) = if let Some((_z, h, t, th)) = view
            .layout_cache
            .as_ref()
            .filter(|(z, _, _, _)| (*z - zoom).abs() < 0.0001)
        {
            (h.clone(), t.clone(), *th)
        } else {
            let h: Vec<f32> = view
                .page_sizes_pt
                .iter()
                .map(|(pw, ph)| effective_page_dim(*pw, *ph, view.rotation_degrees).1 * zoom)
                .collect();
            let t = page_y_offsets(&h, page_gap);
            let th = total_height(&h, page_gap);
            view.layout_cache = Some((zoom, h.clone(), t.clone(), th));
            (h, t, th)
        };

        // Grow the content beyond the viewport only when pages actually
        // overflow, so nothing scrolls horizontally when pages fit. When
        // overflowing, clamp to page width so you can't scroll past page edges.
        let max_page_w = view
            .page_sizes_pt
            .iter()
            .map(|(w, h)| effective_page_dim(*w, *h, view.rotation_degrees).0 * zoom)
            .fold(0.0f32, f32::max);
        let avail_w = ui.available_width();
        let content_w = if max_page_w > avail_w {
            max_page_w
        } else {
            avail_w
        };

        let (rect, response) = ui.allocate_exact_size(
            Vec2::new(content_w, total_h.max(1.0)),
            Sense::click_and_drag(),
        );

        // Text selection interactions
        let pointer_pos = response
            .interact_pointer_pos()
            .or_else(|| ui.ctx().pointer_hover_pos());
        let primary_down = ui.input(|i| i.pointer.primary_down());
        let primary_released = ui.input(|i| i.pointer.primary_released());
        let primary_pressed = ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary));
        let double_clicked = response.double_clicked();
        let triple_clicked = response.triple_clicked();

        if let Some(pos) = pointer_pos {
            // Find page under pointer (binary search by y)
            let mut hit_page: Option<(usize, Rect)> = None;
            let local_y = pos.y - rect.top();
            if local_y >= 0.0 {
                let n = view.page_count.min(tops.len());
                let mut lo = 0usize;
                let mut hi = n;
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    if tops[mid] <= local_y {
                        lo = mid + 1;
                    } else {
                        hi = mid;
                    }
                }
                let idx = lo.saturating_sub(1);
                if idx < n {
                    let h = page_heights_screen[idx];
                    let (ew_pt, _eh_pt) = effective_page_dim(
                        view.page_sizes_pt[idx].0,
                        view.page_sizes_pt[idx].1,
                        view.rotation_degrees,
                    );
                    let w = ew_pt * zoom;
                    let x = rect.left() + ((rect.width() - w) / 2.0).max(0.0);
                    let y = rect.top() + tops[idx];
                    let page_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h));
                    if page_rect.contains(pos) {
                        hit_page = Some((idx, page_rect));
                    }
                }
            }

            if let Some((page_index, page_rect)) = hit_page {
                let bounds = view.page_bounds_pt.get(page_index).copied().unwrap_or((
                    0.0,
                    0.0,
                    view.page_sizes_pt[page_index].0,
                    view.page_sizes_pt[page_index].1,
                ));
                let (pw, ph) = (
                    view.page_sizes_pt[page_index].0,
                    view.page_sizes_pt[page_index].1,
                );
                let rx = (pos.x - page_rect.left()) / zoom;
                let ry = (pos.y - page_rect.top()) / zoom;
                let (ux, uy) = rotated_point_to_page(rx, ry, pw, ph, view.rotation_degrees);
                let page_x = ux + bounds.0;
                let page_y = uy + bounds.1;

                request_page_links_if_needed(view, page_index);
                request_page_stamps_if_needed(view, page_index);
                let stamp_hit = view
                    .stamp_cache
                    .get(&page_index)
                    .and_then(|stamps| hit_test_stamp(stamps, page_x, page_y));
                let link_hit = view
                    .link_cache
                    .get(&page_index)
                    .and_then(|links| hit_test_link(links, page_x, page_y));
                request_page_text_if_needed(view, page_index);
                let text_hit = view
                    .text_cache
                    .get(&page_index)
                    .and_then(|t| hit_test_page_text(t, page_x, page_y))
                    .is_some();
                let dragging_selection = view
                    .selection
                    .as_ref()
                    .is_some_and(|s| s.selecting && primary_down);
                let desired = if stamp_hit.is_some() {
                    egui::CursorIcon::PointingHand
                } else if link_hit.is_some() {
                    egui::CursorIcon::Default
                } else if text_hit || dragging_selection {
                    egui::CursorIcon::Text
                } else {
                    egui::CursorIcon::Default
                };
                if response.hovered() {
                    ui.ctx().set_cursor_icon(desired);
                }

                // Only treat presses inside the visible document area. The
                // geometric page rect extends behind the status bar, so a
                // global press over the status bar must not hit stamps/links.
                let pointer_in_view = ui.clip_rect().contains(pos);
                if pointer_in_view && (primary_pressed || double_clicked || triple_clicked) {
                    request_page_text_if_needed(view, page_index);
                    if let Some(stamp_index) =
                        stamp_hit.filter(|_| primary_pressed && !double_clicked && !triple_clicked)
                    {
                        view.pending_link = None;
                        view.selection = None;
                        view.open_stamp = view
                            .stamp_cache
                            .get(&page_index)
                            .and_then(|s| s.get(stamp_index).cloned());
                        view.stamp_detail_open = false;
                        view.cert_detail_text = None;
                        view.cert_detail_selection = None;
                    } else if triple_clicked || double_clicked {
                        view.pending_link = None;
                        if let Some(page_text) = view.text_cache.get(&page_index).cloned() {
                            if let Some(hit) = hit_test_page_text(&page_text, page_x, page_y) {
                                if triple_clicked {
                                    if let Some((s, e)) = select_line_at(&page_text, hit) {
                                        view.selection = Some(SelectionState {
                                            anchor: s,
                                            focus: e,
                                            selecting: false,
                                        });
                                    }
                                } else if let Some((s, e)) = select_word_at(&page_text, hit) {
                                    view.selection = Some(SelectionState {
                                        anchor: s,
                                        focus: e,
                                        selecting: false,
                                    });
                                }
                            }
                        }
                    } else if let Some(link_index) = link_hit {
                        view.pending_link = Some(PendingLink {
                            page_index,
                            link_index,
                            press_pos: pos,
                        });
                    } else if let Some(page_text) = view.text_cache.get(&page_index).cloned() {
                        if let Some(hit) = hit_test_page_text(&page_text, page_x, page_y) {
                            view.selection = Some(SelectionState {
                                anchor: hit.clone(),
                                focus: hit,
                                selecting: true,
                            });
                        } else {
                            view.selection = None;
                        }
                    } else {
                        view.selection = None;
                    }
                } else if response.dragged() && primary_down {
                    if let Some(pending) = view.pending_link {
                        if should_cancel_link_click(pending.press_pos, pos, 5.0) {
                            let press_page = pending.page_index;
                            view.pending_link = None;
                            request_page_text_if_needed(view, press_page);
                            if let Some(page_text) = view.text_cache.get(&press_page).cloned() {
                                let pbounds = view
                                    .page_bounds_pt
                                    .get(press_page)
                                    .copied()
                                    .unwrap_or((0.0, 0.0, 0.0, 0.0));
                                let mut p_rect = None;
                                if press_page < view.page_count.min(tops.len()) {
                                    let ph = page_heights_screen[press_page];
                                    let (epw_pt, _) = effective_page_dim(
                                        view.page_sizes_pt[press_page].0,
                                        view.page_sizes_pt[press_page].1,
                                        view.rotation_degrees,
                                    );
                                    let pw = epw_pt * zoom;
                                    let px = rect.left() + ((rect.width() - pw) / 2.0).max(0.0);
                                    let py = rect.top() + tops[press_page];
                                    p_rect = Some(Rect::from_min_size(
                                        Pos2::new(px, py),
                                        Vec2::new(pw, ph),
                                    ));
                                }
                                if let Some(pr) = p_rect {
                                    let (pw_pt, ph_pt) = (
                                        view.page_sizes_pt[press_page].0,
                                        view.page_sizes_pt[press_page].1,
                                    );
                                    let rrx = (pending.press_pos.x - pr.left()) / zoom;
                                    let rry = (pending.press_pos.y - pr.top()) / zoom;
                                    let (ux, uy) = rotated_point_to_page(
                                        rrx,
                                        rry,
                                        pw_pt,
                                        ph_pt,
                                        view.rotation_degrees,
                                    );
                                    let ppx = ux + pbounds.0;
                                    let ppy = uy + pbounds.1;
                                    if let Some(anchor) = hit_test_page_text(&page_text, ppx, ppy) {
                                        view.selection = Some(SelectionState {
                                            anchor: anchor.clone(),
                                            focus: anchor,
                                            selecting: true,
                                        });
                                    }
                                }
                            }
                        }
                    }
                    let selecting = view
                        .selection
                        .as_ref()
                        .map(|s| s.selecting)
                        .unwrap_or(false);
                    if selecting {
                        request_page_text_if_needed(view, page_index);
                        if let Some(page_text) = view.text_cache.get(&page_index).cloned() {
                            if let Some(hit) = hit_test_page_text(&page_text, page_x, page_y) {
                                if let Some(sel) = view.selection.as_mut() {
                                    if sel.selecting {
                                        sel.focus = hit;
                                    }
                                }
                            }
                        }
                    }
                }
            } else if primary_pressed {
                view.selection = None;
                view.pending_link = None;
            }
        }

        if primary_down && view.selection.as_ref().is_some_and(|s| s.selecting) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        if primary_released {
            if let Some(pending) = view.pending_link.take() {
                if let Some(pos) = pointer_pos {
                    if !should_cancel_link_click(pending.press_pos, pos, 5.0) {
                        let same_link = if pending.page_index < view.page_count.min(tops.len()) {
                            let ph = page_heights_screen[pending.page_index];
                            let (epw_pt, _) = effective_page_dim(
                                view.page_sizes_pt[pending.page_index].0,
                                view.page_sizes_pt[pending.page_index].1,
                                view.rotation_degrees,
                            );
                            let pw = epw_pt * zoom;
                            let px = rect.left() + ((rect.width() - pw) / 2.0).max(0.0);
                            let py = rect.top() + tops[pending.page_index];
                            let pr = Rect::from_min_size(Pos2::new(px, py), Vec2::new(pw, ph));
                            let pbounds = view
                                .page_bounds_pt
                                .get(pending.page_index)
                                .copied()
                                .unwrap_or((0.0, 0.0, 0.0, 0.0));
                            let (pw_pt, ph_pt) = (
                                view.page_sizes_pt[pending.page_index].0,
                                view.page_sizes_pt[pending.page_index].1,
                            );
                            let rrx = (pos.x - pr.left()) / zoom;
                            let rry = (pos.y - pr.top()) / zoom;
                            let (ux, uy) = rotated_point_to_page(
                                rrx,
                                rry,
                                pw_pt,
                                ph_pt,
                                view.rotation_degrees,
                            );
                            let rpx = ux + pbounds.0;
                            let rpy = uy + pbounds.1;
                            view.link_cache
                                .get(&pending.page_index)
                                .and_then(|links| hit_test_link(links, rpx, rpy))
                                == Some(pending.link_index)
                        } else {
                            false
                        };
                        if same_link {
                            if let Some(links) = view.link_cache.get(&pending.page_index) {
                                if let Some(link) = links.get(pending.link_index) {
                                    match classify_link_target(link) {
                                        LinkTarget::InternalPage(p) => {
                                            view.scroll_to_page = Some(p);
                                            view.pending_scroll_y = None;
                                        }
                                        LinkTarget::ExternalUri(uri) => {
                                            if let Err(e) = open_external_uri(&uri) {
                                                view.status_notice =
                                                    Some(format!("Failed to open link: {e}"));
                                            }
                                        }
                                        LinkTarget::Unsupported => {
                                            view.status_notice =
                                                Some("Link target unsupported".to_string());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(sel) = view.selection.as_mut() {
                sel.selecting = false;
            }
        }
        if let Some(y) = view.pending_scroll_y.take() {
            let target_rect = Rect::from_min_size(
                Pos2::new(rect.left(), rect.top() + y.max(0.0)),
                Vec2::new(rect.width(), 1.0),
            );
            ui.scroll_to_rect(target_rect, Some(egui::Align::TOP));
            view.scroll_to_page = None;
        } else if let Some(target_page) = view.scroll_to_page.take() {
            if target_page < tops.len() {
                let top = tops[target_page];
                let h = page_heights_screen[target_page];
                let target_rect = Rect::from_min_size(
                    Pos2::new(rect.left(), rect.top() + top),
                    Vec2::new(rect.width(), h),
                );
                ui.scroll_to_rect(target_rect, Some(egui::Align::TOP));
            }
        }
        let scroll_offset = ui.clip_rect().top() - rect.top();
        let viewport_h = ui.clip_rect().height();
        let prev_scroll_y = view.last_scroll_y;
        view.last_scroll_y = scroll_offset.max(0.0);
        if (view.last_scroll_y - prev_scroll_y).abs() > 0.5 {
            view.last_scroll_activity = Some(Instant::now());
        }

        let Some(range) = visible_page_range(
            &tops,
            &page_heights_screen,
            scroll_offset.max(0.0),
            viewport_h,
            PREFETCH_PAGES,
        ) else {
            return fatal;
        };

        let mut current_page = *range.start();
        let center_y = scroll_offset.max(0.0) + viewport_h / 2.0;
        let mut best_dist = f32::INFINITY;

        for page_index in range.clone() {
            let top = tops[page_index];
            let h = page_heights_screen[page_index];
            let mid = top + h / 2.0;
            let dist = (mid - center_y).abs();
            if dist < best_dist {
                best_dist = dist;
                current_page = page_index;
            }
        }
        if view.current_page != current_page {
            log::debug!(
                "current_page: {} -> {} (scroll_offset={:.1}, viewport_h={:.1}, zoom={:.3})",
                view.current_page,
                current_page,
                scroll_offset,
                viewport_h,
                view.zoom
            );
        }
        view.current_page = current_page;

        // Dispatch render requests for visible+prefetch pages
        let target_bucket = view.render_zoom_bucket;
        let scroll_delta = ui.ctx().input(|i| i.smooth_scroll_delta.y.abs());
        let scrolling_fast = scroll_delta > 80.0;
        let scroll_recent = view
            .last_scroll_activity
            .is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        let zoom_recent = view
            .last_zoom_activity
            .is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        let zoom_settling = view.pending_zoom.is_some();
        let interacting = scrolling_fast || scroll_recent || zoom_settling || zoom_recent;
        let scrolling_fast = scrolling_fast || scroll_recent || zoom_recent;
        let dispatch_bucket = if scrolling_fast {
            ((target_bucket / 2) / 10 * 10).max(25)
        } else {
            target_bucket
        };
        let dispatch_range = if scrolling_fast {
            visible_page_range(
                &tops,
                &page_heights_screen,
                scroll_offset.max(0.0),
                viewport_h,
                0,
            )
            .unwrap_or(range.clone())
        } else {
            range.clone()
        };
        let mut want: Vec<usize> = dispatch_range.collect();
        want.sort_by_key(|&p| {
            let top = tops[p];
            let h = page_heights_screen[p];
            let mid = top + h / 2.0;
            (mid - center_y).abs() as i32
        });

        let full_ppp = ui.ctx().pixels_per_point();
        let effective_ppp = if scrolling_fast {
            1.0f32.min(full_ppp)
        } else {
            full_ppp
        };
        let effective_dpr = dpr_bucket(effective_ppp);
        let full_dpr = dpr_bucket(full_ppp);
        for page_index in want {
            if interacting {
                break;
            }
            if view.inflight.len() >= MAX_INFLIGHT_RENDERS {
                break;
            }
            let key = RenderKey {
                page_index,
                scale_bucket: dispatch_bucket,
                rotation_degrees: view.rotation_degrees,
                dpr_bucket: effective_dpr,
            };
            if view.cache.contains(&key)
                || view.inflight.contains(&key)
                || view.failed.contains(&key)
            {
                continue;
            }
            view.inflight.insert(key);
            if view
                .worker
                .cmd_tx
                .send(Command::Render {
                    key,
                    request_id: view.request_id,
                    pixels_per_point: effective_ppp,
                })
                .is_err()
            {
                view.inflight.remove(&key);
                fatal = Some("worker disconnected; please reopen the document".to_string());
                break;
            }
        }

        // Idle pre-render: fill spare slots with offscreen pages so later
        // scrolling finds them cached. Foreground dispatch above has priority;
        // zoom changes bump request_id so queued stale pre-renders are skipped.
        let foreground_ready = !interacting
            && fatal.is_none()
            && range.clone().all(|p| {
                let k = RenderKey {
                    page_index: p,
                    scale_bucket: target_bucket,
                    rotation_degrees: view.rotation_degrees,
                    dpr_bucket: full_dpr,
                };
                view.cache.contains(&k) || view.inflight.contains(&k) || view.failed.contains(&k)
            });
        if foreground_ready {
            let cur = view.current_page;
            let mut bg: Vec<usize> = (0..view.page_count)
                .filter(|&p| {
                    let k = RenderKey {
                        page_index: p,
                        scale_bucket: target_bucket,
                        rotation_degrees: view.rotation_degrees,
                        dpr_bucket: full_dpr,
                    };
                    !view.cache.contains(&k)
                        && !view.inflight.contains(&k)
                        && !view.failed.contains(&k)
                })
                .collect();
            bg.sort_by_key(|&p| (p as i32 - cur as i32).unsigned_abs());
            for page_index in bg {
                // Reserve one slot so foreground renders are never starved.
                if view.inflight.len() >= MAX_INFLIGHT_RENDERS.saturating_sub(1) {
                    break;
                }
                let key = RenderKey {
                    page_index,
                    scale_bucket: target_bucket,
                    rotation_degrees: view.rotation_degrees,
                    dpr_bucket: full_dpr,
                };
                view.inflight.insert(key);
                if view
                    .worker
                    .cmd_tx
                    .send(Command::Render {
                        key,
                        request_id: view.request_id,
                        pixels_per_point: full_ppp,
                    })
                    .is_err()
                {
                    view.inflight.remove(&key);
                    fatal = Some("worker disconnected; please reopen the document".to_string());
                    break;
                }
            }
        }

        // Draw visible pages
        let max_tex_uploads = if interacting {
            0
        } else {
            MAX_TEXTURE_UPLOADS_PER_FRAME
        };
        let mut tex_uploads = 0usize;
        for page_index in range {
            let key = RenderKey {
                page_index,
                scale_bucket: target_bucket,
                rotation_degrees: view.rotation_degrees,
                dpr_bucket: full_dpr,
            };
            let (upw, uph) = view.page_sizes_pt[page_index];
            let (ew_pt, _eh_pt) = effective_page_dim(upw, uph, view.rotation_degrees);
            let w = ew_pt * zoom;
            let h = page_heights_screen[page_index];
            let x = rect.left() + ((rect.width() - w) / 2.0).max(0.0);
            let y = rect.top() + tops[page_index];
            let page_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h));

            let mut drew = false;
            let mut draw_key = if view.cache.contains(&key) {
                Some(key)
            } else {
                view.cache
                    .iter()
                    .filter(|(k, _)| k.page_index == page_index)
                    .min_by_key(|(k, _)| {
                        (
                            (k.scale_bucket as i32 - target_bucket as i32).abs(),
                            (k.dpr_bucket as i32 - full_dpr as i32).abs(),
                        )
                    })
                    .map(|(k, _)| *k)
            };
            if let Some(k) = draw_key {
                let needs_upload = view.cache.get(&k).is_some_and(|c| c.texture.is_none());
                if needs_upload && tex_uploads >= max_tex_uploads {
                    // Prefer an already-uploaded fallback to avoid a frame spike.
                    draw_key = view
                        .cache
                        .iter()
                        .filter(|(k2, c)| k2.page_index == page_index && c.texture.is_some())
                        .min_by_key(|(k2, _)| {
                            (
                                (k2.scale_bucket as i32 - target_bucket as i32).abs(),
                                (k2.dpr_bucket as i32 - full_dpr as i32).abs(),
                            )
                        })
                        .map(|(k2, _)| *k2);
                }
            }

            if let Some(k) = draw_key {
                let needs_upload = view.cache.get(&k).is_some_and(|c| c.texture.is_none());
                if needs_upload && tex_uploads < max_tex_uploads {
                    if let Some(cached) = view.cache.get_mut(&k) {
                        if cached.texture.is_none() {
                            cached.texture =
                                Some(make_page_texture(ui.ctx(), k, cached, dark_pages, eye_care));
                            tex_uploads += 1;
                        }
                    }
                }
                if let Some(cached) = view.cache.get(&k) {
                    if let Some(tex) = &cached.texture {
                        ui.painter().image(
                            tex.id(),
                            page_rect,
                            Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        drew = true;
                    }
                }
            }

            if !drew {
                let (bg, stroke, text_color) = if dark_pages {
                    (
                        Color32::from_gray(40),
                        Color32::from_gray(80),
                        Color32::LIGHT_GRAY,
                    )
                } else if eye_care {
                    (
                        Color32::from_rgb(245, 238, 204),
                        Color32::from_rgb(224, 214, 170),
                        Color32::from_rgb(120, 110, 80),
                    )
                } else {
                    (
                        Color32::from_gray(245),
                        Color32::from_gray(210),
                        Color32::from_gray(120),
                    )
                };
                ui.painter().rect_filled(page_rect, 2.0, bg);
                ui.painter().rect_stroke(
                    page_rect,
                    2.0,
                    Stroke::new(1.0_f32, stroke),
                    egui::StrokeKind::Inside,
                );
                let label = if view.failed.contains(&key) {
                    format!("Failed to render page {}", page_index + 1)
                } else {
                    format!("Loading page {}...", page_index + 1)
                };
                ui.painter().text(
                    page_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    label,
                    egui::FontId::proportional(16.0),
                    text_color,
                );
            }

            if let Some(matches) = view.matches_by_page.get(&page_index) {
                let current_on_page = view
                    .current_match
                    .and_then(|ci| view.global_matches.get(ci).copied())
                    .filter(|(p, _)| *p == page_index)
                    .map(|(_, i)| i);
                let bounds = view
                    .page_bounds_pt
                    .get(page_index)
                    .copied()
                    .unwrap_or((0.0, 0.0, upw, uph));
                for (i, r) in matches.iter().enumerate() {
                    let rect = map_search_rect_to_screen(
                        *r,
                        bounds,
                        page_rect,
                        zoom,
                        upw,
                        uph,
                        view.rotation_degrees,
                    );
                    let is_current = current_on_page == Some(i);
                    let fill = if is_current {
                        Color32::from_rgba_unmultiplied(255, 140, 0, 110)
                    } else {
                        Color32::from_rgba_unmultiplied(255, 230, 0, 60)
                    };
                    ui.painter().rect_filled(rect, 0.0, fill);
                    if is_current {
                        ui.painter().rect_stroke(
                            rect,
                            0.0,
                            Stroke::new(1.0_f32, Color32::from_rgb(200, 100, 0)),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
            }

            request_page_stamps_if_needed(view, page_index);
            if let Some(stamps) = view.stamp_cache.get(&page_index) {
                let bounds = view
                    .page_bounds_pt
                    .get(page_index)
                    .copied()
                    .unwrap_or((0.0, 0.0, upw, uph));
                for stamp in stamps {
                    let sr = crate::task::protocol::SearchRect {
                        x0: stamp.bounds_pt.0,
                        y0: stamp.bounds_pt.1,
                        x1: stamp.bounds_pt.2,
                        y1: stamp.bounds_pt.3,
                    };
                    let rect = map_search_rect_to_screen(
                        sr,
                        bounds,
                        page_rect,
                        zoom,
                        upw,
                        uph,
                        view.rotation_degrees,
                    );
                    let fill = if dark_pages {
                        Color32::from_rgba_unmultiplied(80, 120, 180, 5)
                    } else {
                        Color32::from_rgba_unmultiplied(180, 210, 255, 5)
                    };
                    let stroke = if dark_pages {
                        Color32::from_rgba_unmultiplied(120, 160, 220, 35)
                    } else {
                        Color32::from_rgba_unmultiplied(120, 160, 220, 45)
                    };
                    ui.painter().rect_filled(rect, 2.0, fill);
                    ui.painter().rect_stroke(
                        rect,
                        2.0,
                        Stroke::new(1.0_f32, stroke),
                        egui::StrokeKind::Inside,
                    );
                }
            }

            // Copy the ordered selection range out of `view` so highlight
            // rects can be computed below.
            let sel_range = view
                .selection
                .as_ref()
                .map(|sel| ordered_text_pos(sel.anchor.clone(), sel.focus.clone()));
            if let Some((start, end)) = sel_range {
                if page_index >= start.page && page_index <= end.page {
                    if let Some(page_text) = view.text_cache.get(&page_index) {
                        let bounds = view
                            .page_bounds_pt
                            .get(page_index)
                            .copied()
                            .unwrap_or((0.0, 0.0, upw, uph));
                        // One highlight rect per selected LINE: the vertical
                        // extent is tiled to the midpoint between adjacent
                        // selected lines so consecutive lines form one
                        // continuous rectangular block (no gaps); the
                        // horizontal extent follows the selected chars on
                        // that line.
                        let mut sel_lines: Vec<((f32, f32), f32, f32)> = Vec::new();
                        for (bi, block) in page_text.blocks.iter().enumerate() {
                            for (li, line) in block.lines.iter().enumerate() {
                                let mut sel_x0: Option<f32> = None;
                                let mut sel_x1: Option<f32> = None;
                                for (ci, ch) in line.chars.iter().enumerate() {
                                    let pos = TextPos {
                                        page: page_index,
                                        block: bi,
                                        line: li,
                                        char: ci,
                                    };
                                    let pos_end = TextPos {
                                        page: page_index,
                                        block: bi,
                                        line: li,
                                        char: ci + 1,
                                    };
                                    if pos_end <= start || pos >= end {
                                        continue;
                                    }
                                    sel_x0 = Some(match sel_x0 {
                                        Some(v) => v.min(ch.bbox.0),
                                        None => ch.bbox.0,
                                    });
                                    sel_x1 = Some(match sel_x1 {
                                        Some(v) => v.max(ch.bbox.2),
                                        None => ch.bbox.2,
                                    });
                                }
                                if let (Some(x0), Some(x1)) = (sel_x0, sel_x1) {
                                    let (x0, x1) = (x0.max(line.bbox.0), x1.min(line.bbox.2));
                                    if x1 > x0 {
                                        sel_lines.push(((line.bbox.1, line.bbox.3), x0, x1));
                                    }
                                }
                            }
                        }
                        let mut line_rects = Vec::new();
                        let n = sel_lines.len();
                        for (i, ((ly0, ly1), x0, x1)) in sel_lines.iter().enumerate() {
                            let y0 = if i > 0 {
                                (sel_lines[i - 1].0 .1 + ly0) * 0.5
                            } else {
                                *ly0
                            };
                            let y1 = if i + 1 < n {
                                (ly1 + sel_lines[i + 1].0 .0) * 0.5
                            } else {
                                *ly1
                            };
                            if y1 > y0 {
                                line_rects.push(map_search_rect_to_screen(
                                    crate::task::protocol::SearchRect {
                                        x0: *x0,
                                        y0,
                                        x1: *x1,
                                        y1,
                                    },
                                    bounds,
                                    page_rect,
                                    zoom,
                                    upw,
                                    uph,
                                    view.rotation_degrees,
                                ));
                            }
                        }
                        // GPU selection highlight: one uniform semi-transparent
                        // rectangle per line, drawn by a paint callback (zero
                        // CPU per-pixel work, so nothing can jitter or shift
                        // while dragging).
                        for line_rect in line_rects {
                            crate::ui::highlight_gl::draw_highlight(ui, line_rect, dark_pages);
                        }
                    }
                }
            }
        }

        if let Some(text) = selected_text_for_view(view) {
            response.context_menu(|ui| {
                if ui.button("复制").clicked() {
                    ui.ctx().copy_text(text.clone());
                    ui.close();
                }
            });
        }
    }
    fatal
}

impl PdfMateApp {
    fn apply_pending_zoom(&mut self) {
        if let Some(view) = self.active_doc_mut() {
            if let Some((z, at)) = view.pending_zoom {
                if at.elapsed() >= Duration::from_millis(ZOOM_DEBOUNCE_MS) {
                    let new_bucket = scale_bucket_for_zoom(z);
                    if new_bucket != view.render_zoom_bucket {
                        abort_current_render(&view.worker);
                        view.render_zoom_bucket = new_bucket;
                        view.request_id += 1;
                        view.inflight.clear();
                        view.failed.clear();
                    }
                    view.pending_zoom = None;
                }
            }
        }
    }
}
