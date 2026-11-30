use std::path::Path;

use mupdf::{Colorspace, Matrix, MetadataName};

use crate::engine::{error::EngineError, render::RenderedPage};
use crate::task::protocol::SearchRect;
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
        let doc =
            mupdf::Document::open(path_str).map_err(|e| EngineError::OpenFailed(e.to_string()))?;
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
        let page = self
            .doc
            .load_page(index as i32)
            .map_err(|e| EngineError::PageLoadFailed {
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

        let page = self
            .doc
            .load_page(index as i32)
            .map_err(|e| EngineError::PageLoadFailed {
                page: index,
                message: e.to_string(),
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

        clamp_render_size(width_px, height_px, MAX_RENDER_PIXELS).map_err(
            |ClampError::TooLarge| EngineError::RenderTooLarge {
                width: width_px,
                height: height_px,
            },
        )?;

        let ctm = Matrix::new_scale(scale, scale);
        let cs = Colorspace::device_rgb();
        let pixmap =
            page.to_pixmap(&ctm, &cs, 0.0, true)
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

    pub fn search_page(
        &self,
        index: usize,
        needle: &str,
        hit_max: u32,
    ) -> Result<Vec<SearchRect>, EngineError> {
        if index >= self.page_count {
            return Err(EngineError::PageOutOfRange {
                page: index,
                count: self.page_count,
            });
        }
        if needle.is_empty() || hit_max == 0 {
            return Ok(vec![]);
        }
        let page = self
            .doc
            .load_page(index as i32)
            .map_err(|e| EngineError::PageLoadFailed {
                page: index,
                message: e.to_string(),
            })?;
        let quads = page
            .search(needle, hit_max)
            .map_err(|e| EngineError::RenderFailed {
                page: index,
                message: format!("search failed: {e}"),
            })?;
        let mut out = Vec::with_capacity(quads.len());
        for q in quads {
            let r = quad_to_search_rect(
                q.ul.x, q.ul.y, q.ur.x, q.ur.y, q.ll.x, q.ll.y, q.lr.x, q.lr.y,
            );
            if r.x1 > r.x0 && r.y1 > r.y0 {
                out.push(r);
            }
        }
        Ok(out)
    }

    pub fn extract_page_text(
        &self,
        index: usize,
    ) -> Result<crate::task::protocol::PageText, EngineError> {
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
        let bounds = page.bounds().map_err(|e| EngineError::PageLoadFailed {
            page: index,
            message: e.to_string(),
        })?;
        let bounds_pt = (bounds.x0, bounds.y0, bounds.x1, bounds.y1);
        let text_page = page
            .to_text_page(mupdf::TextPageOptions::PRESERVE_LIGATURES)
            .map_err(|e| EngineError::RenderFailed {
                page: index,
                message: format!("text page failed: {e}"),
            })?;
        let mut blocks = Vec::new();
        for block in text_page.blocks() {
            if block.r#type() != mupdf::text_page::TextBlockType::Text {
                continue;
            }
            let mut lines = Vec::new();
            for line in block.lines() {
                let mut chars = Vec::new();
                for ch in line.chars() {
                    let Some(c) = ch.char() else { continue };
                    let q = ch.quad();
                    let bbox = normalize_quad(
                        q.ul.x, q.ul.y, q.ur.x, q.ur.y, q.ll.x, q.ll.y, q.lr.x, q.lr.y,
                    );
                    chars.push(crate::task::protocol::TextChar {
                        bbox,
                        ch: c.to_string(),
                    });
                }
                if chars.is_empty() {
                    continue;
                }
                let lb = line.bounds();
                lines.push(crate::task::protocol::TextLine {
                    bbox: (lb.x0, lb.y0, lb.x1, lb.y1),
                    chars,
                });
            }
            if lines.is_empty() {
                continue;
            }
            let bb = block.bounds();
            blocks.push(crate::task::protocol::TextBlock {
                bbox: (bb.x0, bb.y0, bb.x1, bb.y1),
                lines,
            });
        }
        Ok(crate::task::protocol::PageText {
            page_index: index,
            bounds_pt,
            blocks,
        })
    }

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
                if p < self.page_count {
                    Some(p)
                } else {
                    None
                }
            };
            out.push(crate::task::protocol::LinkAnnotation {
                bounds_pt,
                target_page,
                uri: link.uri,
            });
        }
        Ok(out)
    }

    pub fn extract_document_properties(
        &self,
    ) -> Result<crate::task::protocol::DocumentProperties, EngineError> {
        let get = |name: MetadataName| -> String {
            self.doc
                .metadata(name)
                .ok()
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        Ok(crate::task::protocol::DocumentProperties {
            title: get(MetadataName::Title),
            author: get(MetadataName::Author),
            subject: get(MetadataName::Subject),
            keywords: get(MetadataName::Keywords),
            creator: get(MetadataName::Creator),
            producer: get(MetadataName::Producer),
            creation_date: get(MetadataName::CreationDate),
            mod_date: get(MetadataName::ModDate),
            format: get(MetadataName::Format),
            encryption: get(MetadataName::Encryption),
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn quad_to_search_rect(
    ulx: f32,
    uly: f32,
    urx: f32,
    ury: f32,
    llx: f32,
    lly: f32,
    lrx: f32,
    lry: f32,
) -> SearchRect {
    let x0 = ulx.min(urx).min(llx).min(lrx);
    let x1 = ulx.max(urx).max(llx).max(lrx);
    let y0 = uly.min(ury).min(lly).min(lry);
    let y1 = uly.max(ury).max(lly).max(lry);
    SearchRect { x0, y0, x1, y1 }
}

#[allow(clippy::too_many_arguments)]
fn normalize_quad(
    ulx: f32,
    uly: f32,
    urx: f32,
    ury: f32,
    llx: f32,
    lly: f32,
    lrx: f32,
    lry: f32,
) -> (f32, f32, f32, f32) {
    let x0 = ulx.min(urx).min(llx).min(lrx);
    let x1 = ulx.max(urx).max(llx).max(lrx);
    let y0 = uly.min(ury).min(lly).min(lry);
    let y1 = uly.max(ury).max(lly).max(lry);
    (x0, y0, x1, y1)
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

#[cfg(test)]
mod tests {
    use super::quad_to_search_rect;

    #[test]
    fn quad_to_search_rect_normalizes_min_max() {
        let rect = quad_to_search_rect(10.0, 20.0, 30.0, 20.0, 10.0, 40.0, 30.0, 40.0);
        assert_eq!(rect.x0, 10.0);
        assert_eq!(rect.y0, 20.0);
        assert_eq!(rect.x1, 30.0);
        assert_eq!(rect.y1, 40.0);
    }
}
