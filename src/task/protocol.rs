use std::path::PathBuf;

use crate::engine::{error::EngineError, render::RenderedPage};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RenderKey {
    pub page_index: usize,
    pub scale_bucket: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SearchRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

#[derive(Debug)]
pub enum Command {
    Open(PathBuf),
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
    Fatal(String),
}
