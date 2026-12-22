//! Plain-Rust rules of the Tree. The Slint Tree shows the rows it is given. This module decides which nodes of the flat,
//! pre-ordered `items` list are visible, which visible row is the parent of each row (so Left can move the focus to it),
//! how `expanded` toggles, and how an avatar picture loads from a path. The `TreeModel` global of `rimelight_ui/ui/components/
//! tree.slint` is wired to these by [`crate::wire_ui!`], which every app and the gallery expand.

use slint::{Image, SharedString};

/// One node of the caller's flat list. Depth 0 is a top-level node. A node's children follow it in the list, each one
/// deeper than its parent. `has_children` is the item's `hasChildren` flag: a node can have children that are not in
/// the list (a folder whose subfolders are not loaded yet), and then it still draws a chevron.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlatNode {
    pub depth: usize,
    pub expanded: bool,
    pub has_children: bool,
}

/// A visible row: the index of its node in the flat list, its depth and state, whether the node has children (its flag,
/// or the next node is deeper), and the visible row of its parent (`None` for a top-level row).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisibleRow {
    pub node: usize,
    pub depth: usize,
    pub expanded: bool,
    pub has_children: bool,
    pub parent_row: Option<usize>,
}

/// The visible rows of a flat list, in order. A node is hidden when any ancestor is collapsed.
pub fn visible_rows(nodes: &[FlatNode]) -> Vec<VisibleRow> {
    let mut rows = Vec::new();
    // Depth of the nearest collapsed node. Nodes deeper than it are hidden until a node at or above that depth.
    let mut hide_below: Option<usize> = None;
    // (depth, row) of the visible rows on the path to the current node.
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
        let has_children = flat.has_children
            || nodes
                .get(node + 1)
                .is_some_and(|next| next.depth > flat.depth);
        let row = rows.len();
        rows.push(VisibleRow {
            node,
            depth: flat.depth,
            expanded: flat.expanded,
            has_children,
            parent_row: path.last().map(|&(_, parent)| parent),
        });
        path.push((flat.depth, row));
        if !flat.expanded {
            hide_below = Some(flat.depth);
        }
    }
    rows
}

/// `expanded` with `id` removed when it is there, else with `id` added at the end.
pub fn toggled(expanded: &[SharedString], id: &str) -> Vec<SharedString> {
    if expanded.iter().any(|e| e.as_str() == id) {
        expanded
            .iter()
            .filter(|e| e.as_str() != id)
            .cloned()
            .collect()
    } else {
        let mut next = expanded.to_vec();
        next.push(SharedString::from(id));
        next
    }
}

/// The picture of an avatar from its source path. An empty source gives an empty image; a path that does not load gives
/// an empty image too (the Avatar then shows its text).
pub fn avatar_image(src: &str) -> Image {
    if src.is_empty() {
        return Image::default();
    }
    Image::load_from_path(std::path::Path::new(src)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(depth: usize, expanded: bool) -> FlatNode {
        FlatNode {
            depth,
            expanded,
            has_children: false,
        }
    }

    #[test]
    fn collapsed_nodes_hide_their_descendants() {
        let nodes = [
            node(0, true),
            node(1, false),
            node(2, true),
            node(1, true),
            node(0, false),
            node(1, true),
        ];
        let rows: Vec<usize> = visible_rows(&nodes).iter().map(|r| r.node).collect();
        assert_eq!(rows, vec![0, 1, 3, 4]);
    }

    #[test]
    fn parent_rows_and_children_flags() {
        let nodes = [node(0, true), node(1, true), node(0, true)];
        let rows = visible_rows(&nodes);
        assert!(rows[0].has_children && rows[0].parent_row.is_none());
        assert_eq!(rows[1].parent_row, Some(0));
        assert!(!rows[1].has_children);
        assert!(!rows[2].has_children && rows[2].parent_row.is_none());
    }

    #[test]
    fn has_children_flag_shows_a_chevron_without_listed_children() {
        let nodes = [
            FlatNode {
                depth: 0,
                expanded: false,
                has_children: true,
            },
            node(0, false),
        ];
        let rows = visible_rows(&nodes);
        assert!(rows[0].has_children);
        assert!(!rows[1].has_children);
    }

    #[test]
    fn toggled_adds_then_removes() {
        let once = toggled(&[], "a");
        assert_eq!(once.len(), 1);
        let twice = toggled(&once, "a");
        assert!(twice.is_empty());
    }
}
