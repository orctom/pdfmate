pub fn visible_page_range(
    page_tops: &[f32],
    page_heights: &[f32],
    scroll_y: f32,
    viewport_h: f32,
    prefetch: usize,
) -> Option<std::ops::RangeInclusive<usize>> {
    assert_eq!(page_tops.len(), page_heights.len());
    let n = page_tops.len();
    if n == 0 {
        return None;
    }

    let scroll_bottom = scroll_y + viewport_h;
    // Find first page whose bottom > scroll_y
    let mut lo = 0usize;
    let mut hi = n;
    while lo < hi {
        let mid = (lo + hi) / 2;
        if page_tops[mid] + page_heights[mid] <= scroll_y {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    let first = lo;

    // Find last page whose top < scroll_bottom
    let mut lo2 = 0usize;
    let mut hi2 = n;
    while lo2 < hi2 {
        let mid = (lo2 + hi2) / 2;
        if page_tops[mid] < scroll_bottom {
            lo2 = mid + 1;
        } else {
            hi2 = mid;
        }
    }
    let last = lo2.saturating_sub(1);

    let (first, last) = if first < n && last < n && first <= last {
        (first, last)
    } else {
        // No overlap: pick nearest to center
        let center = scroll_y + viewport_h / 2.0;
        let mut nearest = 0usize;
        let mut best_dist = f32::INFINITY;
        for i in 0..n {
            let mid = page_tops[i] + page_heights[i] / 2.0;
            let dist = (mid - center).abs();
            if dist < best_dist {
                best_dist = dist;
                nearest = i;
            }
        }
        (nearest, nearest)
    };

    let start = first.saturating_sub(prefetch);
    let end = (last + prefetch).min(n - 1);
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
