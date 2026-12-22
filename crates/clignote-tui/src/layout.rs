//! The window tree: how split panes are arranged.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitDir {
    /// Horizontal dividing line — panes stacked top/bottom (vim's `:split`, `C-w s`).
    Horizontal,
    /// Vertical dividing line — panes side by side (vim's `:vsplit`, `C-w v`).
    Vertical,
}

/// Recursive window tree. Leaves hold an index into the app's pane list; splits nest
/// freely so hsplit and vsplit can combine (e.g. one tall pane on the left,
/// two stacked panes on the right) and any number of panes is supported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneLayout {
    Leaf(usize),
    Split {
        dir: SplitDir,
        children: Vec<PaneLayout>,
    },
}

impl PaneLayout {
    /// Pane indices in left-to-right / top-to-bottom tree order.
    pub fn leaves(&self) -> Vec<usize> {
        let mut out = Vec::new();
        self.collect_leaves(&mut out);
        out
    }

    fn collect_leaves(&self, out: &mut Vec<usize>) {
        match self {
            PaneLayout::Leaf(idx) => out.push(*idx),
            PaneLayout::Split { children, .. } => {
                for c in children {
                    c.collect_leaves(out);
                }
            }
        }
    }

    /// Replace the leaf holding `target` with a new split of `[target, new_idx]`.
    pub fn split_leaf(&mut self, target: usize, new_idx: usize, dir: SplitDir) -> bool {
        match self {
            PaneLayout::Leaf(idx) if *idx == target => {
                *self = PaneLayout::Split {
                    dir,
                    children: vec![PaneLayout::Leaf(target), PaneLayout::Leaf(new_idx)],
                };
                true
            }
            PaneLayout::Leaf(_) => false,
            PaneLayout::Split { children, .. } => children
                .iter_mut()
                .any(|c| c.split_leaf(target, new_idx, dir)),
        }
    }

    /// Remove the leaf holding `target`, collapsing any split left with a
    /// single child so the tree stays minimal.
    pub fn remove_leaf(&mut self, target: usize) {
        if let PaneLayout::Split { children, .. } = self {
            children.retain(|c| c != &PaneLayout::Leaf(target));
            for child in children.iter_mut() {
                child.remove_leaf(target);
            }
            if children.len() == 1 {
                *self = children.remove(0);
            }
        }
    }

    /// Decrement every leaf index greater than `removed_idx` by one, to stay
    /// in sync after removing that pane from the list.
    pub fn renumber_after_removal(&mut self, removed_idx: usize) {
        match self {
            PaneLayout::Leaf(idx) => {
                if *idx > removed_idx {
                    *idx -= 1;
                }
            }
            PaneLayout::Split { children, .. } => {
                for c in children.iter_mut() {
                    c.renumber_after_removal(removed_idx);
                }
            }
        }
    }
}
