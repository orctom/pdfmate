pub fn visible_page_range(
    page_tops: &[f32],
    page_heights: &[f32],
    scroll_y: f32,
    viewport_h: f32,
    prefetch: usize,
) -> Option<std::ops::RangeInclusive<usize>> {
    assert_eq!(page_tops.len(), page_heights.len());
    if page_tops.is_empty() {
        return None;
    }

    let scroll_bottom = scroll_y + viewport_h;
    let mut first = None;
    let mut last = None;

    for i in 0..page_tops.len() {
        let top = page_tops[i];
        let bottom = top + page_heights[i];
        let overlaps = bottom > scroll_y && top < scroll_bottom;
        if overlaps {
            if first.is_none() {
                first = Some(i);
            }
            last = Some(i);
        }
    }

    let (first, last) = match (first, last) {
        (Some(f), Some(l)) => (f, l),
        _ => {
            let mut nearest = 0usize;
            let mut best_dist = f32::INFINITY;
            let center = scroll_y + viewport_h / 2.0;
            for i in 0..page_tops.len() {
                let mid = page_tops[i] + page_heights[i] / 2.0;
                let dist = (mid - center).abs();
                if dist < best_dist {
                    best_dist = dist;
                    nearest = i;
                }
            }
            (nearest, nearest)
        }
    };

    let start = first.saturating_sub(prefetch);
    let end = (last + prefetch).min(page_tops.len() - 1);
    Some(start..=end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_visible_pages_and_prefetch() {
        let tops = vec![0.0, 110.0, 320.0];
        let heights = vec![100.0, 200.0, 50.0];
        let range = visible_page_range(&tops, &heights, 120.0, 100.0, 1).unwrap();
        assert_eq!(range, 0..=2);
    }

    #[test]
    fn clamps_prefetch_at_edges() {
        let tops = vec![0.0, 100.0, 200.0];
        let heights = vec![100.0, 100.0, 100.0];
        let range = visible_page_range(&tops, &heights, 0.0, 50.0, 2).unwrap();
        assert_eq!(range, 0..=2);
    }

    #[test]
    fn empty_pages_returns_none() {
        let range = visible_page_range(&[], &[], 0.0, 100.0, 2);
        assert!(range.is_none());
    }
}
