pub fn page_y_offsets(page_heights_pt: &[f32], gap_pt: f32) -> Vec<f32> {
    let mut offsets = Vec::with_capacity(page_heights_pt.len());
    let mut y = 0.0_f32;
    for (i, h) in page_heights_pt.iter().enumerate() {
        offsets.push(y);
        y += *h;
        if i + 1 < page_heights_pt.len() {
            y += gap_pt;
        }
    }
    offsets
}

pub fn total_height(page_heights_pt: &[f32], gap_pt: f32) -> f32 {
    if page_heights_pt.is_empty() {
        return 0.0;
    }
    let heights: f32 = page_heights_pt.iter().sum();
    let gaps = gap_pt * (page_heights_pt.len() as f32 - 1.0);
    heights + gaps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_offsets_with_gap() {
        let offsets = page_y_offsets(&[100.0, 200.0, 50.0], 10.0);
        assert_eq!(offsets, vec![0.0, 110.0, 320.0]);
    }

    #[test]
    fn computes_total_height() {
        assert_eq!(total_height(&[100.0, 200.0, 50.0], 10.0), 370.0);
    }
}
