use super::{PrintError, PrintRequest};

pub fn print_document(req: &PrintRequest) -> Result<(), PrintError> {
    if !req.path.exists() {
        return Err(PrintError::DialogFailed(format!(
            "file not found: {}",
            req.path.display()
        )));
    }

    #[cfg(target_os = "macos")]
    {
        macos_impl::print_document(req)
    }

    #[cfg(not(target_os = "macos"))]
    {
        Err(PrintError::UnsupportedPlatform("macos".to_string()))
    }
}

#[cfg(target_os = "macos")]
mod macos_impl {
    use super::{PrintError, PrintRequest};
    use objc2::AllocAnyThread;
    use objc2_app_kit::{NSPrintInfo, NSPrintOperation};
    use objc2_foundation::{MainThreadMarker, NSCopying, NSString, NSURL};
    use objc2_pdf_kit::{PDFDocument, PDFPrintScalingMode};

    pub fn print_document(req: &PrintRequest) -> Result<(), PrintError> {
        let mtm = MainThreadMarker::new().ok_or_else(|| {
            PrintError::DialogFailed("printing must run on main thread".to_string())
        })?;

        let path = req
            .path
            .to_str()
            .ok_or_else(|| PrintError::DialogFailed("invalid path encoding".to_string()))?;
        let ns_path = NSString::from_str(path);
        let url = NSURL::fileURLWithPath(&ns_path);
        let pdf_doc = unsafe { PDFDocument::initWithURL(PDFDocument::alloc(), &url) }
            .ok_or_else(|| PrintError::DialogFailed("failed to load PDF for printing".to_string()))?;

        let print_info = unsafe { NSPrintInfo::sharedPrintInfo().copy() };
        let op = unsafe {
            pdf_doc.printOperationForPrintInfo_scalingMode_autoRotate(
                Some(&print_info),
                PDFPrintScalingMode::PageScaleDownToFit,
                true,
                mtm,
            )
        }
        .ok_or_else(|| PrintError::DialogFailed("failed to create print operation".to_string()))?;

        unsafe {
            op.setShowsPrintPanel(true);
            op.setShowsProgressPanel(true);
        }

        let ok = unsafe { op.runOperation() };
        if ok {
            Ok(())
        } else {
            Err(PrintError::Cancelled)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn missing_file_maps_to_dialog_failed() {
        let req = PrintRequest {
            path: PathBuf::from("/nope/missing.pdf"),
            current_page: 0,
            page_count: 1,
        };
        let err = print_document(&req).unwrap_err();
        assert!(matches!(err, PrintError::DialogFailed(_)));
    }
}
