use thiserror::Error;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("failed to open document: {0}")]
    OpenFailed(String),
    #[error("password required")]
    PasswordRequired,
    #[error("incorrect password")]
    PasswordIncorrect,
    #[error("failed to load page {page}: {message}")]
    PageLoadFailed { page: usize, message: String },
    #[error("failed to render page {page}: {message}")]
    RenderFailed { page: usize, message: String },
    #[error("page {page} out of range (count {count})")]
    PageOutOfRange { page: usize, count: usize },
    #[error("render too large: {width}x{height} pixels")]
    RenderTooLarge { width: u32, height: u32 },
}

impl From<mupdf::Error> for EngineError {
    fn from(err: mupdf::Error) -> Self {
        EngineError::OpenFailed(err.to_string())
    }
}
