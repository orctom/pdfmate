#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocNode {
    pub id: u32,
    pub title: String,
    pub page_index: Option<usize>,
    pub children: Vec<TocNode>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toc_node_holds_children() {
        let node = TocNode {
            id: 1,
            title: "Root".to_string(),
            page_index: Some(0),
            children: vec![TocNode {
                id: 2,
                title: "Child".to_string(),
                page_index: Some(1),
                children: vec![],
            }],
        };
        assert_eq!(node.children.len(), 1);
    }
}
