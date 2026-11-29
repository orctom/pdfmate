use std::path::PathBuf;

use crate::engine::{error::EngineError, render::RenderedPage};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RenderKey {
    pub page_index: usize,
    pub scale_bucket: u32,
}

#[derive(Debug)]
pub enum Command {
    Open(PathBuf),
    Render {
        key: RenderKey,
        request_id: u64,
        pixels_per_point: f32,
    },
    Close,
}

#[derive(Debug)]
pub enum WorkerEvent {
    Opened {
        page_count: usize,
        page_sizes_pt: Vec<(f32, f32)>,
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
    Fatal(String),
}
