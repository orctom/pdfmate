#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocNode {
    pub id: u32,
    pub title: String,
    pub page_index: Option<usize>,
    pub children: Vec<TocNode>,
}

pub fn from_mupdf_outline(nodes: &[mupdf::Outline], next_id: &mut u32) -> Vec<TocNode> {
    nodes
        .iter()
        .map(|n| {
            let id = *next_id;
            *next_id += 1;
            let title = if n.title.trim().is_empty() {
                "Untitled".to_string()
            } else {
                n.title.clone()
            };
            let page_index = n.page.map(|p| p as usize);
            let children = from_mupdf_outline(&n.down, next_id);
            TocNode {
                id,
                title,
                page_index,
                children,
            }
        })
        .collect()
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
