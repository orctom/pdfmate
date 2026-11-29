use crate::engine::toc::TocNode;

pub fn flatten_jumpable(nodes: &[TocNode]) -> Vec<(u32, usize)> {
    let mut out = Vec::new();
    fn walk(nodes: &[TocNode], out: &mut Vec<(u32, usize)>) {
        for node in nodes {
            if let Some(page) = node.page_index {
                out.push((node.id, page));
            }
            walk(&node.children, out);
        }
    }
    walk(nodes, &mut out);
    out
}

pub fn active_toc_id(nodes: &[TocNode], current_page: usize, page_count: usize) -> Option<u32> {
    let mut active = None;
    for (id, page) in flatten_jumpable(nodes) {
        if page < page_count && page <= current_page {
            active = Some(id);
        }
    }
    active
}

pub fn page_for_node(nodes: &[TocNode], id: u32) -> Option<usize> {
    for node in nodes {
        if node.id == id {
            return node.page_index;
        }
        if let Some(found) = page_for_node(&node.children, id) {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<TocNode> {
        vec![
            TocNode {
                id: 1,
                title: "A".into(),
                page_index: Some(0),
                children: vec![TocNode {
                    id: 2,
                    title: "A1".into(),
                    page_index: Some(2),
                    children: vec![],
                }],
            },
            TocNode {
                id: 3,
                title: "B".into(),
                page_index: Some(5),
                children: vec![],
            },
            TocNode {
                id: 4,
                title: "C".into(),
                page_index: None,
                children: vec![],
            },
        ]
    }

    #[test]
    fn flatten_jumpable_returns_preorder_jumpable_nodes() {
        assert_eq!(flatten_jumpable(&sample()), vec![(1, 0), (2, 2), (3, 5)]);
    }

    #[test]
    fn active_toc_id_selects_nearest_preceding_jumpable_item() {
        let nodes = sample();
        assert_eq!(active_toc_id(&nodes, 0, 100), Some(1));
        assert_eq!(active_toc_id(&nodes, 3, 100), Some(2));
        assert_eq!(active_toc_id(&nodes, 99, 100), Some(3));
    }

    #[test]
    fn active_toc_id_returns_none_when_no_jumpable_items() {
        let nodes = vec![TocNode {
            id: 1,
            title: "X".into(),
            page_index: None,
            children: vec![],
        }];
        assert_eq!(active_toc_id(&nodes, 0, 10), None);
    }

    #[test]
    fn page_for_node_finds_nested_node() {
        let nodes = sample();
        assert_eq!(page_for_node(&nodes, 2), Some(2));
        assert_eq!(page_for_node(&nodes, 999), None);
    }

    #[test]
    fn active_toc_id_ignores_non_jumpable_nodes() {
        let nodes = vec![
            TocNode {
                id: 1,
                title: "NoPage".into(),
                page_index: None,
                children: vec![],
            },
            TocNode {
                id: 2,
                title: "Page2".into(),
                page_index: Some(2),
                children: vec![],
            },
        ];
        assert_eq!(active_toc_id(&nodes, 1, 10), None);
        assert_eq!(active_toc_id(&nodes, 2, 10), Some(2));
    }

    #[test]
    fn active_toc_id_ignores_out_of_range_page_index() {
        let nodes = vec![TocNode {
            id: 1,
            title: "Bad".into(),
            page_index: Some(99),
            children: vec![],
        }];
        assert_eq!(active_toc_id(&nodes, 99, 3), None);
    }
}
