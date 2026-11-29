use std::path::Path;

use mupdf::{Colorspace, Matrix};

use crate::engine::{error::EngineError, render::RenderedPage};
use crate::util::clamp::{clamp_render_size, ClampError};

const MAX_RENDER_PIXELS: u64 = 4096 * 4096;

pub struct PdfDoc {
    doc: mupdf::Document,
    page_count: usize,
}

impl PdfDoc {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, EngineError> {
        let path = path.as_ref();
        let path_str = path
            .to_str()
            .ok_or_else(|| EngineError::OpenFailed("invalid utf-8 path".to_string()))?;
        let doc = mupdf::Document::open(path_str)
            .map_err(|e| EngineError::OpenFailed(e.to_string()))?;
        let page_count = doc
            .page_count()
            .map_err(|e| EngineError::OpenFailed(e.to_string()))? as usize;
        Ok(Self { doc, page_count })
    }

    pub fn page_count(&self) -> usize {
        self.page_count
    }

    pub fn page_size_pt(&self, index: usize) -> Result<(f32, f32), EngineError> {
        let (x0, y0, x1, y1) = self.page_bounds_pt(index)?;
        Ok(((x1 - x0).max(1.0), (y1 - y0).max(1.0)))
    }

    pub fn page_bounds_pt(&self, index: usize) -> Result<(f32, f32, f32, f32), EngineError> {
        if index >= self.page_count {
            return Err(EngineError::PageOutOfRange {
                page: index,
                count: self.page_count,
            });
        }
        let page = self.doc.load_page(index as i32).map_err(|e| EngineError::PageLoadFailed {
            page: index,
            message: e.to_string(),
        })?;
        let bounds = page.bounds().map_err(|e| EngineError::PageLoadFailed {
            page: index,
            message: e.to_string(),
        })?;
        Ok((bounds.x0, bounds.y0, bounds.x1, bounds.y1))
    }

    pub fn toc(&self) -> Vec<crate::engine::toc::TocNode> {
        match self.doc.outlines() {
            Ok(outlines) => {
                let mut next_id = 1u32;
                crate::engine::toc::from_mupdf_outline(&outlines, &mut next_id, self.page_count())
            }
            Err(e) => {
                log::warn!("failed to read outline: {e}");
                vec![]
            }
        }
    }

    pub fn render_page(
        &self,
        index: usize,
        scale_bucket: u32,
        pixels_per_point: f32,
    ) -> Result<RenderedPage, EngineError> {
        if index >= self.page_count {
            return Err(EngineError::PageOutOfRange {
                page: index,
                count: self.page_count,
            });
        }

        let page = self.doc.load_page(index as i32).map_err(|e| {
            EngineError::PageLoadFailed {
                page: index,
                message: e.to_string(),
            }
        })?;
        let bounds = page.bounds().map_err(|e| EngineError::PageLoadFailed {
            page: index,
            message: e.to_string(),
        })?;

        let scale = (scale_bucket as f32 / 100.0) * pixels_per_point;
        let width_pt = (bounds.x1 - bounds.x0).max(1.0);
        let height_pt = (bounds.y1 - bounds.y0).max(1.0);
        let width_px = (width_pt * scale).ceil().max(1.0) as u32;
        let height_px = (height_pt * scale).ceil().max(1.0) as u32;

        clamp_render_size(width_px, height_px, MAX_RENDER_PIXELS).map_err(|ClampError::TooLarge| {
            EngineError::RenderTooLarge {
                width: width_px,
                height: height_px,
            }
        })?;

        let ctm = Matrix::new_scale(scale, scale);
        let cs = Colorspace::device_rgb();
        let pixmap = page
            .to_pixmap(&ctm, &cs, 0.0, true)
            .map_err(|e| EngineError::RenderFailed {
                page: index,
                message: e.to_string(),
            })?;

        let rgba = pixmap_to_rgba(&pixmap);
        let width = pixmap.width();
        let height = pixmap.height();

        Ok(RenderedPage {
            page_index: index,
            scale_bucket,
            width,
            height,
            rgba,
        })
    }
}

fn pixmap_to_rgba(pixmap: &mupdf::Pixmap) -> Vec<u8> {
    let samples = pixmap.samples();
    let n = pixmap.n() as usize;
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    let mut rgba = Vec::with_capacity(w * h * 4);

    if n == 4 {
        rgba.extend_from_slice(samples);
    } else if n == 3 {
        for px in samples.chunks_exact(3) {
            rgba.push(px[0]);
            rgba.push(px[1]);
            rgba.push(px[2]);
            rgba.push(255);
        }
    } else if n == 1 {
        for &g in samples.iter() {
            rgba.push(g);
            rgba.push(g);
            rgba.push(g);
            rgba.push(255);
        }
    } else {
        // Fallback: best effort, treat as RGB-like
        for chunk in samples.chunks(n) {
            let r = chunk.first().copied().unwrap_or(0);
            let g = chunk.get(1).copied().unwrap_or(r);
            let b = chunk.get(2).copied().unwrap_or(r);
            let a = chunk.get(3).copied().unwrap_or(255);
            rgba.push(r);
            rgba.push(g);
            rgba.push(b);
            rgba.push(a);
        }
    }
    rgba
}
