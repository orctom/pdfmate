use super::{PrintError, PrintRequest};

fn fit_rect(src_w: i32, src_h: i32, dst_w: i32, dst_h: i32) -> (i32, i32, i32, i32) {
    let src_ratio = src_w as f64 / src_h.max(1) as f64;
    let dst_ratio = dst_w as f64 / dst_h.max(1) as f64;
    let (w, h) = if src_ratio > dst_ratio {
        (dst_w, (dst_w as f64 / src_ratio).round() as i32)
    } else {
        (((dst_h as f64) * src_ratio).round() as i32, dst_h)
    };
    let x = (dst_w - w) / 2;
    let y = (dst_h - h) / 2;
    (x, y, w.max(1), h.max(1))
}

pub fn print_document(req: &PrintRequest) -> Result<(), PrintError> {
    if !req.path.exists() {
        return Err(PrintError::DialogFailed(format!(
            "file not found: {}",
            req.path.display()
        )));
    }
    print_document_impl(req)
}

#[cfg(target_os = "windows")]
fn print_document_impl(req: &PrintRequest) -> Result<(), PrintError> {
    use std::mem::size_of;
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::{
        DeleteDC, EndDoc, EndPage, GetDeviceCaps, StartDocW, StartPage, StretchDIBits, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HORZRES, LOGPIXELSX, LOGPIXELSY, SRCCOPY,
        VERTRES,
    };
    use windows::Win32::Graphics::Printing::DOCINFOW;
    use windows::Win32::UI::Controls::Dialogs::{
        PrintDlgExW, PD_ALLPAGES, PD_CURRENTPAGE, PD_PAGENUMS, PD_RETURNDC,
        PD_USEDEVMODECOPIESANDCOLLATE, PRINTDLGEXW,
    };

    unsafe {
        let mut page_range = windows::Win32::UI::Controls::Dialogs::PRINTPAGERANGE {
            nFromPage: 1,
            nToPage: req.page_count.max(1) as u32,
        };
        let mut pd: PRINTDLGEXW = std::mem::zeroed();
        pd.lStructSize = size_of::<PRINTDLGEXW>() as u32;
        pd.Flags = PD_RETURNDC | PD_USEDEVMODECOPIESANDCOLLATE | PD_ALLPAGES;
        pd.nCopies = 1;
        pd.nMinPage = 1;
        pd.nMaxPage = req.page_count.max(1) as u32;
        pd.nPageRanges = 1;
        pd.nMaxPageRanges = 1;
        pd.lpPageRanges = &mut page_range;
        pd.nStartPage = 1;
        pd.nEndPage = req.page_count.max(1) as u32;

        let hr = PrintDlgExW(&mut pd);
        if hr.is_err() {
            return Err(PrintError::DialogFailed(format!(
                "PrintDlgExW failed: {:?}",
                hr
            )));
        }
        if pd.dwResultAction == 0 {
            return Err(PrintError::Cancelled);
        }
        let hdc = pd.hDC;
        if hdc.is_invalid() {
            return Err(PrintError::DialogFailed("invalid printer DC".to_string()));
        }

        let result = (|| -> Result<(), PrintError> {
            let doc_name: Vec<u16> = "PDFMate Print\0".encode_utf16().collect();
            let mut doc_info: DOCINFOW = std::mem::zeroed();
            doc_info.cbSize = size_of::<DOCINFOW>() as i32;
            doc_info.lpszDocName = PCWSTR(doc_name.as_ptr());
            let job = StartDocW(hdc, &doc_info);
            if job <= 0 {
                return Err(PrintError::DialogFailed("StartDocW failed".to_string()));
            }

            let page_w = GetDeviceCaps(Some(hdc), HORZRES);
            let page_h = GetDeviceCaps(Some(hdc), VERTRES);
            let dpi_x = GetDeviceCaps(Some(hdc), LOGPIXELSX).max(150) as f32;
            let dpi_y = GetDeviceCaps(Some(hdc), LOGPIXELSY).max(150) as f32;

            let doc = mupdf::Document::open(req.path.to_string_lossy().as_ref())
                .map_err(|e| PrintError::DialogFailed(format!("open pdf failed: {e}")))?;
            let page_count = doc
                .page_count()
                .map_err(|e| PrintError::DialogFailed(format!("page count failed: {e}")))?
                as usize;

            let mut pages: Vec<usize> = Vec::new();
            if (pd.Flags & PD_PAGENUMS) == PD_PAGENUMS
                && pd.nPageRanges > 0
                && !pd.lpPageRanges.is_null()
            {
                let ranges = std::slice::from_raw_parts(pd.lpPageRanges, pd.nPageRanges as usize);
                for r in ranges {
                    let start = r.nFromPage.saturating_sub(1) as usize;
                    let end = (r.nToPage as usize).min(page_count);
                    for p in start..end {
                        if p < page_count {
                            pages.push(p);
                        }
                    }
                }
            } else if (pd.Flags & PD_CURRENTPAGE) == PD_CURRENTPAGE {
                if req.current_page < page_count {
                    pages.push(req.current_page);
                }
            } else {
                pages.extend(0..page_count);
            }
            if pages.is_empty() {
                pages.extend(0..page_count);
            }

            let copies = (pd.nCopies as usize).max(1);
            for _copy in 0..copies {
                for &page_index in &pages {
                    if StartPage(hdc) <= 0 {
                        return Err(PrintError::DialogFailed("StartPage failed".to_string()));
                    }

                    let page = doc
                        .load_page(page_index as i32)
                        .map_err(|e| PrintError::DialogFailed(format!("load page failed: {e}")))?;
                    let zoom_x = dpi_x / 72.0;
                    let zoom_y = dpi_y / 72.0;
                    let matrix = mupdf::Matrix::new_scale(zoom_x, zoom_y);
                    let pixmap = page
                        .to_pixmap(&matrix, &mupdf::Colorspace::device_rgb(), false, true)
                        .map_err(|e| PrintError::DialogFailed(format!("render failed: {e}")))?;
                    let width = pixmap.width() as i32;
                    let height = pixmap.height() as i32;
                    let samples = pixmap.samples();
                    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
                    for px in samples.chunks(3) {
                        if px.len() == 3 {
                            bgra.extend_from_slice(&[px[2], px[1], px[0], 255]);
                        }
                    }

                    let mut bmi: BITMAPINFO = std::mem::zeroed();
                    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                    bmi.bmiHeader.biWidth = width;
                    bmi.bmiHeader.biHeight = -height;
                    bmi.bmiHeader.biPlanes = 1;
                    bmi.bmiHeader.biBitCount = 32;
                    bmi.bmiHeader.biCompression = BI_RGB.0;

                    let (dx, dy, dw, dh) = fit_rect(width, height, page_w, page_h);
                    let drawn = StretchDIBits(
                        hdc,
                        dx,
                        dy,
                        dw,
                        dh,
                        0,
                        0,
                        width,
                        height,
                        Some(bgra.as_ptr() as *const _),
                        &bmi,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    );
                    if drawn == 0 {
                        let _ = EndPage(hdc);
                        return Err(PrintError::DialogFailed("StretchDIBits failed".to_string()));
                    }

                    if EndPage(hdc) <= 0 {
                        return Err(PrintError::DialogFailed("EndPage failed".to_string()));
                    }
                }
            }

            if EndDoc(hdc) <= 0 {
                return Err(PrintError::DialogFailed("EndDoc failed".to_string()));
            }
            Ok(())
        })();

        let _ = DeleteDC(hdc);
        if !pd.hDevMode.is_invalid() {
            let _ = windows::Win32::Foundation::GlobalFree(pd.hDevMode);
        }
        if !pd.hDevNames.is_invalid() {
            let _ = windows::Win32::Foundation::GlobalFree(pd.hDevNames);
        }
        result
    }
}

#[cfg(not(target_os = "windows"))]
fn print_document_impl(_req: &PrintRequest) -> Result<(), PrintError> {
    Err(PrintError::UnsupportedPlatform("windows".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_rect_centers_wide_image() {
        let (x, y, w, h) = fit_rect(200, 100, 100, 100);
        assert_eq!(x, 0);
        assert_eq!(w, 100);
        assert!(y >= 0);
        assert!(h <= 100);
    }
}
