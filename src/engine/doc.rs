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
    pub fn open(path: impl AsRef<Path>, password: Option<&str>) -> Result<Self, EngineError> {
        let path = path.as_ref();
        let path_str = path
            .to_str()
            .ok_or_else(|| EngineError::OpenFailed("invalid utf-8 path".to_string()))?;
        let mut doc =
            mupdf::Document::open(path_str).map_err(|e| EngineError::OpenFailed(e.to_string()))?;
        let needs_pw = doc
            .needs_password()
            .map_err(|e| EngineError::OpenFailed(e.to_string()))?;
        if needs_pw {
            match password {
                Some(pw) => {
                    let ok = doc
                        .authenticate(pw)
                        .map_err(|e| EngineError::OpenFailed(e.to_string()))?;
                    if !ok {
                        return Err(EngineError::PasswordIncorrect);
                    }
                }
                None => return Err(EngineError::PasswordRequired),
            }
        }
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
        rotation_degrees: i32,
        render_abort: Option<&std::sync::Mutex<usize>>,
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
        let rot = rotation_degrees.rem_euclid(360);
        let (out_w_pt, out_h_pt) = if rot == 90 || rot == 270 {
            (height_pt, width_pt)
        } else {
            (width_pt, height_pt)
        };
        let width_px = (out_w_pt * scale).ceil().max(1.0) as u32;
        let height_px = (out_h_pt * scale).ceil().max(1.0) as u32;

        clamp_render_size(width_px, height_px, MAX_RENDER_PIXELS).map_err(
            |ClampError::TooLarge| EngineError::RenderTooLarge {
                width: width_px,
                height: height_px,
            },
        )?;

        // Build CTM: translate origin, rotate around (0,0), translate into positive area, scale
        let mut ctm = Matrix::new_translate(-bounds.x0, -bounds.y0);
        if rot != 0 {
            ctm = ctm * Matrix::new_rotate(rot as f32);
        }
        let (tx, ty) = match rot {
            90 => (height_pt, 0.0_f32),
            180 => (width_pt, height_pt),
            270 => (0.0_f32, width_pt),
            _ => (0.0_f32, 0.0_f32),
        };
        if tx != 0.0 || ty != 0.0 {
            ctm = ctm * Matrix::new_translate(tx, ty);
        }
        ctm = ctm * Matrix::new_scale(scale, scale);

        let cs = Colorspace::device_rgb();
        let mut pixmap = mupdf::Pixmap::new_with_w_h(&cs, width_px as i32, height_px as i32, false)
            .map_err(|e| EngineError::RenderFailed {
                page: index,
                message: e.to_string(),
            })?;
        pixmap
            .clear_with(0xff)
            .map_err(|e| EngineError::RenderFailed {
                page: index,
                message: e.to_string(),
            })?;
        let device =
            mupdf::Device::from_pixmap(&pixmap).map_err(|e| EngineError::RenderFailed {
                page: index,
                message: e.to_string(),
            })?;
        let render_result = if let Some(abort) = render_abort {
            #[repr(C)]
            struct CookieMirror {
                inner: *mut mupdf_sys::fz_cookie,
            }
            let cookie = mupdf::Cookie::new().map_err(|e| EngineError::RenderFailed {
                page: index,
                message: e.to_string(),
            })?;
            let ptr = unsafe {
                let m: &CookieMirror = &*(&cookie as *const mupdf::Cookie as *const CookieMirror);
                m.inner as usize
            };
            if let Ok(mut g) = abort.lock() {
                *g = ptr;
            }
            let res = page.run_with_cookie(&device, &ctm, &cookie).map_err(|e| {
                EngineError::RenderFailed {
                    page: index,
                    message: e.to_string(),
                }
            });
            if let Ok(mut g) = abort.lock() {
                *g = 0;
            }
            res
        } else {
            page.run(&device, &ctm)
                .map_err(|e| EngineError::RenderFailed {
                    page: index,
                    message: e.to_string(),
                })
        };
        drop(device);
        render_result?;

        let rgba = pixmap_to_rgba(&pixmap);
        let width = pixmap.width();
        let height = pixmap.height();

        let dpr_bucket = (pixels_per_point * 100.0).round().clamp(10.0, 400.0) as u32;
        Ok(RenderedPage {
            page_index: index,
            scale_bucket,
            dpr_bucket,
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
            .to_text_page(mupdf::TextPageFlags::PRESERVE_LIGATURES)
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
            let target_page = link.dest.as_ref().and_then(|d| {
                let p = d.loc.page_number as usize;
                if p < self.page_count {
                    Some(p)
                } else {
                    None
                }
            });
            out.push(crate::task::protocol::LinkAnnotation {
                bounds_pt,
                target_page,
                uri: link.uri,
            });
        }
        Ok(out)
    }

    pub fn extract_page_stamps(
        &self,
        index: usize,
    ) -> Result<Vec<crate::task::protocol::StampAnnotation>, EngineError> {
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
        Ok(extract_page_stamps(page))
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

/// Best-effort extraction of signature/stamp widgets from a PDF page.
/// Uses mupdf-rs 0.8 high-level APIs for iteration/bounds/type; falls back to
/// PdfObject traversal for signature dict fields and cert extraction.
fn extract_page_stamps(page: mupdf::Page) -> Vec<crate::task::protocol::StampAnnotation> {
    use mupdf::pdf::{PdfAnnotationType, PdfPage, WidgetType};

    let pdf_page = match PdfPage::try_from(page) {
        Ok(p) => p,
        Err(_) => return vec![],
    };

    let mut out = Vec::new();
    let mut seen_xrefs: std::collections::HashSet<i32> = std::collections::HashSet::new();

    // Widgets (includes signature widgets)
    for widget in pdf_page.widgets() {
        let annot = widget.annotation();
        let xref = annot.xref().unwrap_or(-1);
        if xref >= 0 && !seen_xrefs.insert(xref) {
            continue;
        }
        let is_signed = widget.is_signed().unwrap_or(false);
        let is_sig_widget = matches!(widget.r#type(), Ok(WidgetType::Signature));
        if !is_signed && !is_sig_widget {
            continue;
        }
        let bounds = match annot.bounds() {
            Ok(r) => r,
            Err(_) => continue,
        };
        let bounds_pt = (
            bounds.x0.min(bounds.x1),
            bounds.y0.min(bounds.y1),
            bounds.x0.max(bounds.x1),
            bounds.y0.max(bounds.y1),
        );
        if bounds_pt.2 <= bounds_pt.0 || bounds_pt.3 <= bounds_pt.1 {
            continue;
        }
        let field_name = widget.name().unwrap_or(None).unwrap_or_default();
        let (
            signer,
            reason,
            location,
            date,
            cert_subject,
            cert_issuer,
            cert_valid_from,
            cert_valid_to,
            validity,
            cert_detail,
        ) = signature_info_from_widget(&widget);
        out.push(crate::task::protocol::StampAnnotation {
            bounds_pt,
            is_signed: is_signed || is_sig_widget,
            field_name,
            signer,
            reason,
            location,
            date,
            cert_subject,
            cert_issuer,
            cert_valid_from,
            cert_valid_to,
            validity,
            cert_detail,
        });
    }

    // Stamp annotations (non-widget)
    for annot in pdf_page.annotations() {
        let atype = match annot.r#type() {
            Ok(t) => t,
            Err(_) => continue,
        };
        if !matches!(atype, PdfAnnotationType::Stamp) {
            continue;
        }
        let xref = annot.xref().unwrap_or(-1);
        if xref >= 0 && !seen_xrefs.insert(xref) {
            continue;
        }
        let bounds = match annot.bounds() {
            Ok(r) => r,
            Err(_) => continue,
        };
        let bounds_pt = (
            bounds.x0.min(bounds.x1),
            bounds.y0.min(bounds.y1),
            bounds.x0.max(bounds.x1),
            bounds.y0.max(bounds.y1),
        );
        if bounds_pt.2 <= bounds_pt.0 || bounds_pt.3 <= bounds_pt.1 {
            continue;
        }
        let (
            signer,
            reason,
            location,
            date,
            cert_subject,
            cert_issuer,
            cert_valid_from,
            cert_valid_to,
            validity,
            cert_detail,
        ) = signature_info_from_annot_obj(annot.object());
        out.push(crate::task::protocol::StampAnnotation {
            bounds_pt,
            is_signed: false,
            field_name: String::new(),
            signer,
            reason,
            location,
            date,
            cert_subject,
            cert_issuer,
            cert_valid_from,
            cert_valid_to,
            validity,
            cert_detail,
        });
    }

    log::debug!("stamps found: {}", out.len());
    out
}

fn signature_info_from_widget(
    widget: &mupdf::pdf::PdfWidget,
) -> (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
) {
    let obj = widget.annotation().object();
    signature_info_from_annot_obj(obj)
}

fn pdf_obj_to_string(obj: &mupdf::pdf::PdfObject) -> String {
    obj.as_string().unwrap_or_default().trim().to_string()
}

fn signature_info_from_annot_obj(
    obj: mupdf::pdf::PdfObject,
) -> (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
) {
    let sig_obj = obj.get_dict("V").ok().flatten().unwrap_or(obj);
    let read = |key: &str| -> String {
        sig_obj
            .get_dict(key)
            .ok()
            .flatten()
            .map(|o| pdf_obj_to_string(&o))
            .unwrap_or_default()
    };
    let signer = read("Name");
    let reason = read("Reason");
    let location = read("Location");
    let date = read("M");
    let (cert_subject, cert_issuer, cert_valid_from, cert_valid_to, validity, cert_detail) =
        sig_obj
            .get_dict("Contents")
            .ok()
            .flatten()
            .and_then(|c| c.as_bytes().ok().filter(|b| !b.is_empty()))
            .map(|b| parse_cert_bytes(&b))
            .unwrap_or_else(default_cert_details);
    (
        signer,
        reason,
        location,
        date,
        cert_subject,
        cert_issuer,
        cert_valid_from,
        cert_valid_to,
        validity,
        cert_detail,
    )
}

fn default_cert_details() -> (String, String, String, String, String, String) {
    (
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        "未知".to_string(),
        String::new(),
    )
}

fn parse_cert_bytes(bytes: &[u8]) -> (String, String, String, String, String, String) {
    let tmp_path = std::env::temp_dir().join(format!(
        "pdfmate-sig-{}-{}.der",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    if std::fs::write(&tmp_path, bytes).is_err() {
        return default_cert_details();
    }
    let out = std::process::Command::new("openssl")
        .args(["pkcs7", "-inform", "DER", "-in"])
        .arg(&tmp_path)
        .args(["-print_certs", "-text", "-noout"])
        .output();
    let _ = std::fs::remove_file(&tmp_path);
    let Ok(out) = out else {
        return default_cert_details();
    };
    let text = decode_openssl_escapes(&String::from_utf8_lossy(&out.stdout));
    if text.trim().is_empty() {
        return default_cert_details();
    }
    let subject_raw = extract_openssl_field(&text, "Subject:");
    let issuer_raw = extract_openssl_field(&text, "Issuer:");
    let valid_from = extract_openssl_field(&text, "Not Before:");
    let valid_to = extract_openssl_field(&text, "Not After :")
        .if_empty_then(|| extract_openssl_field(&text, "Not After:"));
    let validity = compute_validity(&valid_from, &valid_to);
    let subject = summarize_dn(&subject_raw);
    let issuer = summarize_dn(&issuer_raw);
    (subject, issuer, valid_from, valid_to, validity, text)
}

fn extract_openssl_field(text: &str, key: &str) -> String {
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(key) {
            return decode_openssl_escapes(rest.trim());
        }
    }
    String::new()
}

fn decode_openssl_escapes(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() && bytes[i + 1] == b'x' {
            let h1 = bytes[i + 2] as char;
            let h2 = bytes[i + 3] as char;
            if let (Some(a), Some(b)) = (h1.to_digit(16), h2.to_digit(16)) {
                out.push((a * 16 + b) as u8);
                i += 4;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn summarize_dn(dn: &str) -> String {
    let dn = dn.trim();
    if dn.is_empty() {
        return String::new();
    }
    let parts = split_dn_parts(dn);
    let cn = parts
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("CN"))
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    let o = parts
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("O"))
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    let cn_name = extract_cn_name(cn);
    if !cn_name.is_empty() {
        return cn_name;
    }
    if !o.is_empty() {
        return o.to_string();
    }
    dn.to_string()
}

fn split_dn_parts(dn: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for part in dn.split(',') {
        let part = part.trim();
        if let Some((k, v)) = part.split_once('=') {
            out.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    out
}

fn extract_cn_name(cn: &str) -> String {
    let cn = cn.trim();
    if cn.is_empty() {
        return String::new();
    }
    // Chinese seal CN often: PREFIX@公司名@USCC@序号
    if cn.contains('@') {
        let segs: Vec<&str> = cn.split('@').filter(|s| !s.trim().is_empty()).collect();
        // Prefer segment containing CJK chars
        if let Some(s) = segs.iter().find(|s| s.chars().any(is_cjk)) {
            return s.trim().to_string();
        }
        // Otherwise pick the longest segment that isn't obviously a code
        if let Some(s) = segs.iter().max_by_key(|s| s.len()) {
            return s.trim().to_string();
        }
    }
    cn.to_string()
}

fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{4E00}'..='\u{9FFF}'
        | '\u{3400}'..='\u{4DBF}'
        | '\u{F900}'..='\u{FAFF}'
    )
}

trait IfEmpty {
    fn if_empty_then(self, f: impl FnOnce() -> String) -> String;
}
impl IfEmpty for String {
    fn if_empty_then(self, f: impl FnOnce() -> String) -> String {
        if self.trim().is_empty() {
            f()
        } else {
            self
        }
    }
}

fn compute_validity(from: &str, to: &str) -> String {
    // Best-effort: openssl gives e.g. "Dec 21 16:00:00 2025 GMT"
    let from_t = chrono_parse_openssl(from);
    let to_t = chrono_parse_openssl(to);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    match (from_t, to_t) {
        (Some(f), Some(t)) => {
            if now < f {
                "未生效".to_string()
            } else if now > t {
                "已过期".to_string()
            } else {
                "有效（在有效期内）".to_string()
            }
        }
        _ => "未知".to_string(),
    }
}

fn chrono_parse_openssl(s: &str) -> Option<i64> {
    // Format: "Dec 22 15:59:59 2026 GMT" or with weekday
    let s = s.trim();
    let parts: Vec<&str> = s.split_whitespace().collect();
    // Try to find pattern: Mon DD HH:MM:SS YYYY GMT
    if parts.len() < 5 {
        return None;
    }
    let (mon, day, time, year) = if parts.len() == 5 {
        (parts[0], parts[1], parts[2], parts[3])
    } else if parts.len() >= 6 {
        (parts[1], parts[2], parts[3], parts[4])
    } else {
        return None;
    };
    let month = match mon {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let day: i64 = day.parse().ok()?;
    let year: i64 = year.parse().ok()?;
    let tm: Vec<&str> = time.split(':').collect();
    if tm.len() != 3 {
        return None;
    }
    let h: i64 = tm[0].parse().ok()?;
    let m: i64 = tm[1].parse().ok()?;
    let sec: i64 = tm[2].parse().ok()?;
    // rough unix timestamp (UTC)
    Some(days_from_civil(year, month, day) * 86400 + h * 3600 + m * 60 + sec)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = m as u64;
    let d = d as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe as i64 - 719468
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
        for px in samples.as_chunks::<3>().0 {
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
