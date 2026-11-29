use std::path::PathBuf;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "linux")]
mod linux;

#[derive(Debug, Clone)]
pub struct PrintRequest {
    pub path: PathBuf,
    pub current_page: usize,
    pub page_count: usize,
}

#[derive(Debug, Clone)]
pub enum PrintError {
    UnsupportedPlatform(String),
    BackendUnavailable(String),
    DialogFailed(String),
    Cancelled,
}

impl PrintError {
    pub fn user_message(&self) -> String {
        match self {
            PrintError::Cancelled => String::new(),
            PrintError::UnsupportedPlatform(msg) => format!("Printing unsupported: {msg}"),
            PrintError::BackendUnavailable(msg) => format!("Printing unavailable: {msg}"),
            PrintError::DialogFailed(msg) => format!("Print failed: {msg}"),
        }
    }
}

pub fn print_document(req: &PrintRequest) -> Result<(), PrintError> {
    if !req.path.exists() {
        return Err(PrintError::DialogFailed(format!(
            "file not found: {}",
            req.path.display()
        )));
    }
    #[cfg(target_os = "macos")]
    {
        return macos::print_document(req);
    }
    #[cfg(target_os = "windows")]
    {
        return windows::print_document(req);
    }
    #[cfg(target_os = "linux")]
    {
        return linux::print_document(req);
    }
    #[allow(unreachable_code)]
    Err(PrintError::UnsupportedPlatform(
        std::env::consts::OS.to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn cancelled_has_no_error_message() {
        assert_eq!(PrintError::Cancelled.user_message(), "");
    }

    #[test]
    fn backend_unavailable_message_is_readable() {
        let msg = PrintError::BackendUnavailable("cups missing".into()).user_message();
        assert!(msg.contains("cups missing"));
    }

    #[test]
    fn request_holds_document_info() {
        let req = PrintRequest {
            path: PathBuf::from("/tmp/a.pdf"),
            current_page: 2,
            page_count: 10,
        };
        assert_eq!(req.current_page, 2);
        assert_eq!(req.page_count, 10);
    }
}
