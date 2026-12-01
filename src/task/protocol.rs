use std::path::PathBuf;

use crate::engine::{error::EngineError, render::RenderedPage};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RenderKey {
    pub page_index: usize,
    pub scale_bucket: u32,
    pub rotation_degrees: i32,
    pub dpr_bucket: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SearchRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

#[derive(Debug, Clone)]
pub struct TextChar {
    pub bbox: (f32, f32, f32, f32),
    pub ch: String,
}

#[derive(Debug, Clone)]
pub struct TextLine {
    pub bbox: (f32, f32, f32, f32),
    pub chars: Vec<TextChar>,
}

#[derive(Debug, Clone)]
pub struct TextBlock {
    pub bbox: (f32, f32, f32, f32),
    pub lines: Vec<TextLine>,
}

#[derive(Debug, Clone)]
pub struct PageText {
    pub page_index: usize,
    pub bounds_pt: (f32, f32, f32, f32),
    pub blocks: Vec<TextBlock>,
}

#[derive(Debug, Clone)]
pub struct LinkAnnotation {
    pub bounds_pt: (f32, f32, f32, f32),
    pub target_page: Option<usize>,
    pub uri: String,
}

#[derive(Debug, Clone)]
pub struct StampAnnotation {
    pub bounds_pt: (f32, f32, f32, f32),
    pub is_signed: bool,
    pub field_name: String,
    pub signer: String,
    pub reason: String,
    pub location: String,
    pub date: String,
    pub cert_subject: String,
    pub cert_issuer: String,
    pub cert_valid_from: String,
    pub cert_valid_to: String,
    pub validity: String,
    pub cert_detail: String,
}

#[derive(Debug, Clone)]
pub struct DocumentProperties {
    pub title: String,
    pub author: String,
    pub subject: String,
    pub keywords: String,
    pub creator: String,
    pub producer: String,
    pub creation_date: String,
    pub mod_date: String,
    pub format: String,
    pub encryption: String,
}

#[derive(Debug)]
pub enum Command {
    Open {
        path: PathBuf,
        password: Option<String>,
    },
    Render {
        key: RenderKey,
        request_id: u64,
        pixels_per_point: f32,
    },
    SearchStart {
        search_id: u64,
        query: String,
    },
    SearchCancel {
        search_id: u64,
    },
    GetPageText {
        page_index: usize,
        request_id: u64,
    },
    GetPageLinks {
        page_index: usize,
        request_id: u64,
    },
    GetPageStamps {
        page_index: usize,
        request_id: u64,
    },
    GetDocumentProperties {
        request_id: u64,
    },
    Close,
}

#[derive(Debug)]
pub enum WorkerEvent {
    Opened {
        page_count: usize,
        page_sizes_pt: Vec<(f32, f32)>,
        page_bounds_pt: Vec<(f32, f32, f32, f32)>,
        failed_pages: Vec<usize>,
        toc: Vec<crate::engine::toc::TocNode>,
    },
    PasswordRequired {
        path: PathBuf,
        was_wrong: bool,
    },
    PageReady {
        page: RenderedPage,
        request_id: u64,
    },
    PageFailed {
        key: RenderKey,
        request_id: u64,
        error: EngineError,
    },
    SearchStarted {
        search_id: u64,
        query: String,
        page_count: usize,
    },
    SearchPageResult {
        search_id: u64,
        page_index: usize,
        matches: Vec<SearchRect>,
    },
    SearchFinished {
        search_id: u64,
        total_matches: usize,
        truncated: bool,
    },
    SearchCancelled {
        search_id: u64,
    },
    SearchFailed {
        search_id: u64,
        message: String,
    },
    PageTextReady {
        request_id: u64,
        text: PageText,
    },
    PageTextFailed {
        request_id: u64,
        page_index: usize,
        message: String,
    },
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
    PageStampsReady {
        request_id: u64,
        page_index: usize,
        stamps: Vec<StampAnnotation>,
    },
    PageStampsFailed {
        request_id: u64,
        page_index: usize,
        message: String,
    },
    DocumentPropertiesReady {
        request_id: u64,
        props: DocumentProperties,
    },
    DocumentPropertiesFailed {
        request_id: u64,
        message: String,
    },
    Fatal(String),
}
