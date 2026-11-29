#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaxPixels(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClampError {
    TooLarge,
}

pub fn clamp_render_size(width: u32, height: u32, max_pixels: u64) -> Result<(), ClampError> {
    let pixels = width as u64 * height as u64;
    if pixels > max_pixels {
        Err(ClampError::TooLarge)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_huge_render_request() {
        let err = clamp_render_size(10000, 10000, 4096 * 4096).unwrap_err();
        assert_eq!(err, ClampError::TooLarge);
    }

    #[test]
    fn allows_reasonable_render_request() {
        assert!(clamp_render_size(1000, 1000, 4096 * 4096).is_ok());
    }
}
