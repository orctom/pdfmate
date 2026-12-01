#[derive(Debug, Clone)]
pub struct RenderedPage {
    pub page_index: usize,
    pub scale_bucket: u32,
    pub dpr_bucket: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
