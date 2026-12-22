//! Plain-Rust rules of the Sidebar. The Slint Sidebar shows the rows it is given. Slint cannot recurse through a struct, so
//! the caller's items are one flat, pre-ordered list: each item carries its `depth` (1 for a top-level item, deeper for its
//! children). This module decides which items are visible (a collapsible item hides its descendants while it is closed),
//! whether a visible row is pushed right because its parent is a Pinned or Group sub-row, and whether a row has children.
//! The `SidebarModel` global of `rimelight_ui/ui/components/sidebar.slint` is wired to these by [`crate::wire_ui!`].

/// One item of the caller's flat list, reduced to what the visibility rules read. `depth` is 1 at the top. `collapsible`
/// is true for a heading, a Pinned row and a Group row (the kinds that fold). `sub_row` is true for a Pinned and a Group
/// row (the rows under them are pushed right). `open` is the expanded state of a collapsible item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SidebarNode {
    pub depth: usize,
    pub collapsible: bool,
    pub sub_row: bool,
    pub open: bool,
}

/// A visible row: the index of its item in the flat list (the index the Sidebar reports in `activated`, `toggled` and
/// `selected`), its depth, whether the next item is deeper (it has children), whether it is expanded and whether its
/// parent is a sub-row (so the row is pushed right).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisibleSidebarRow {
    pub node: usize,
    pub depth: usize,
    pub has_children: bool,
    pub expanded: bool,
    pub indented: bool,
}

/// The visible rows of a flat list, in order. An item is hidden when an ancestor is collapsible and closed.
pub fn visible_rows(nodes: &[SidebarNode]) -> Vec<VisibleSidebarRow> {
    let mut rows = Vec::new();
    // Depth of the nearest closed collapsible item. Items deeper than it are hidden until an item at or above that depth.
    let mut hide_below: Option<usize> = None;
    // (depth, node) of the visible ancestors on the path to the current item.
    let mut path: Vec<(usize, usize)> = Vec::new();
    for (node, flat) in nodes.iter().enumerate() {
        if let Some(depth) = hide_below {
            if flat.depth > depth {
                continue;
            }
            hide_below = None;
        }
        while path.last().is_some_and(|&(depth, _)| depth >= flat.depth) {
            path.pop();
        }
        let has_children = nodes
            .get(node + 1)
            .is_some_and(|next| next.depth > flat.depth);
        let indented = path
            .last()
            .is_some_and(|&(_, parent)| nodes[parent].sub_row);
        rows.push(VisibleSidebarRow {
            node,
            depth: flat.depth,
            has_children,
            expanded: flat.open,
            indented,
        });
        path.push((flat.depth, node));
        if flat.collapsible && !flat.open {
            hide_below = Some(flat.depth);
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(depth: usize, collapsible: bool, sub_row: bool, open: bool) -> SidebarNode {
        SidebarNode {
            depth,
            collapsible,
            sub_row,
            open,
        }
    }

    #[test]
    fn closed_heading_hides_its_rows() {
        let nodes = [
            node(1, true, false, true),
            node(2, false, false, false),
            node(1, true, false, false),
            node(2, false, false, false),
            node(1, false, false, false),
        ];
        let rows: Vec<usize> = visible_rows(&nodes).iter().map(|r| r.node).collect();
        assert_eq!(rows, vec![0, 1, 2, 4]);
    }

    #[test]
    fn rows_under_a_sub_row_are_indented() {
        let nodes = [
            node(1, true, false, true),
            node(2, true, true, true),
            node(3, false, false, false),
            node(2, false, false, false),
        ];
        let rows = visible_rows(&nodes);
        assert!(!rows[0].indented);
        assert!(!rows[1].indented);
        assert!(rows[2].indented);
        assert!(!rows[3].indented);
        assert!(rows[0].has_children && rows[1].has_children);
        assert!(!rows[2].has_children);
    }

    #[test]
    fn a_page_under_a_heading_is_not_indented() {
        let nodes = [node(1, true, false, true), node(2, false, false, false)];
        let rows = visible_rows(&nodes);
        assert!(!rows[1].indented);
    }
}
