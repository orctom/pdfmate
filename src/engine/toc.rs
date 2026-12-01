#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocNode {
    pub id: u32,
    pub title: String,
    pub page_index: Option<usize>,
    pub children: Vec<TocNode>,
}

pub fn from_mupdf_outline(
    nodes: &[mupdf::Outline],
    next_id: &mut u32,
    page_count: usize,
) -> Vec<TocNode> {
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
            let page_index = n.dest.as_ref().and_then(|d| {
                let idx = d.loc.page_number as usize;
                if idx < page_count {
                    Some(idx)
                } else {
                    log::warn!("outline page index {idx} out of range (page_count {page_count})");
                    None
                }
            });
            let children = from_mupdf_outline(&n.down, next_id, page_count);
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

    #[test]
    fn from_mupdf_outline_clamps_out_of_range_pages() {
        let outlines = vec![mupdf::Outline {
            title: "Bad".to_string(),
            uri: None,
            dest: Some(mupdf::link::LinkDestination {
                loc: mupdf::document::Location {
                    chapter: 0,
                    page_in_chapter: 99,
                    page_number: 99,
                },
                kind: mupdf::destination::DestinationKind::Fit,
            }),
            down: vec![],
        }];
        let mut next_id = 1;
        let nodes = from_mupdf_outline(&outlines, &mut next_id, 3);
        assert_eq!(nodes[0].page_index, None);
    }
}
