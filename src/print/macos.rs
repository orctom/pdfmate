use super::{PrintError, PrintRequest};

pub fn print_document(_req: &PrintRequest) -> Result<(), PrintError> {
    Err(PrintError::BackendUnavailable(
        "macOS print backend not implemented".to_string(),
    ))
}
