use super::{PrintError, PrintRequest};
use std::process::Command;

fn command_exists(cmd: &str) -> bool {
    Command::new("sh")
        .arg("-lc")
        .arg(format!("command -v {cmd} >/dev/null 2>&1"))
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn select_print_command(has_lp: bool, has_lpr: bool) -> Option<&'static str> {
    if has_lp {
        Some("lp")
    } else if has_lpr {
        Some("lpr")
    } else {
        None
    }
}

pub fn print_document(req: &PrintRequest) -> Result<(), PrintError> {
    if !req.path.exists() {
        return Err(PrintError::DialogFailed(format!(
            "file not found: {}",
            req.path.display()
        )));
    }
    let has_lp = command_exists("lp");
    let has_lpr = command_exists("lpr");
    let cmd = select_print_command(has_lp, has_lpr).ok_or_else(|| {
        PrintError::BackendUnavailable(
            "no supported print command found (lp/lpr); install CUPS".to_string(),
        )
    })?;
    // Best-effort Linux backend: submits PDF via CUPS/lpr. Native dialog parity
    // depends on desktop environment integration and is tracked in manual acceptance.
    let output = Command::new(cmd)
        .arg(&req.path)
        .output()
        .map_err(|e| PrintError::DialogFailed(format!("failed to run {cmd}: {e}")))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(PrintError::DialogFailed(format!("{cmd} failed: {stderr}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_lp() {
        assert_eq!(select_print_command(true, true), Some("lp"));
    }

    #[test]
    fn none_when_missing() {
        assert_eq!(select_print_command(false, false), None);
    }
}
