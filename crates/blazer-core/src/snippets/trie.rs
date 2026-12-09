//! Keyword trie for snippet triggers.
//!
//! A keyword becomes a path of symbols: an optional word separator, its
//! characters (matched exactly, or case-folded when the snippet propagates
//! case), then an optional word separator. Every node keeps both its matches
//! and its children, so a keyword that is a prefix of another (`;a` with a
//! trailing separator vs `;ab`) never hides it.

/// Index of a node in [`Trie::nodes`]; the root is 0.
pub type NodeId = u32;

#[derive(Debug, Default)]
struct Node {
    /// Sorted by char for binary search.
    exact: Vec<(char, NodeId)>,
    /// Sorted by lowercase char; for case-propagating keywords.
    folded: Vec<(char, NodeId)>,
    separator: Option<NodeId>,
    /// Snippets whose keyword ends here, in definition order.
    matches: Vec<u32>,
}

/// One symbol of a keyword path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Symbol {
    Char(char),
    FoldedChar(char),
    Separator,
}

#[derive(Debug)]
pub struct Trie {
    nodes: Vec<Node>,
    /// Longest keyword path, in symbols.
    depth: usize,
}

impl Default for Trie {
    fn default() -> Self {
        Self {
            nodes: vec![Node::default()],
            depth: 0,
        }
    }
}

pub const ROOT: NodeId = 0;

impl Trie {
    /// Add `snippet` at the end of `symbols`.
    pub fn insert(&mut self, symbols: &[Symbol], snippet: u32) {
        let mut node = ROOT;
        for &symbol in symbols {
            node = self.child_or_insert(node, symbol);
        }
        self.nodes[node as usize].matches.push(snippet);
        self.depth = self.depth.max(symbols.len());
    }

    pub fn depth(&self) -> usize {
        self.depth
    }

    pub fn matches(&self, node: NodeId) -> &[u32] {
        &self.nodes[node as usize].matches
    }

    pub fn separator(&self, node: NodeId) -> Option<NodeId> {
        self.nodes[node as usize].separator
    }

    /// The node `c` leads to from `node`, exactly or case-folded.
    pub fn step(&self, node: NodeId, c: char, out: &mut impl FnMut(NodeId)) {
        let n = &self.nodes[node as usize];
        if let Ok(i) = n.exact.binary_search_by_key(&c, |&(k, _)| k) {
            out(n.exact[i].1);
        }
        if !n.folded.is_empty() {
            let lower = fold(c);
            if let Ok(i) = n.folded.binary_search_by_key(&lower, |&(k, _)| k) {
                out(n.folded[i].1);
            }
        }
    }

    fn child_or_insert(&mut self, node: NodeId, symbol: Symbol) -> NodeId {
        let next = NodeId::try_from(self.nodes.len()).unwrap_or(NodeId::MAX);
        let n = &mut self.nodes[node as usize];
        let found = match symbol {
            Symbol::Separator => {
                if let Some(child) = n.separator {
                    Ok(child)
                } else {
                    n.separator = Some(next);
                    Err(())
                }
            }
            Symbol::Char(c) => insert_sorted(&mut n.exact, c, next),
            Symbol::FoldedChar(c) => insert_sorted(&mut n.folded, fold(c), next),
        };
        found.unwrap_or_else(|()| {
            self.nodes.push(Node::default());
            next
        })
    }
}

/// `Ok(existing)` or inserts `(c, next)` keeping order and returns `Err`.
fn insert_sorted(edges: &mut Vec<(char, NodeId)>, c: char, next: NodeId) -> Result<NodeId, ()> {
    match edges.binary_search_by_key(&c, |&(k, _)| k) {
        Ok(i) => Ok(edges[i].1),
        Err(i) => {
            edges.insert(i, (c, next));
            Err(())
        }
    }
}

/// Simple case folding: a char's first lowercase mapping.
pub fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(trie: &Trie, text: &str) -> Vec<NodeId> {
        let mut nodes = vec![ROOT];
        for c in text.chars() {
            let mut next = Vec::new();
            for &n in &nodes {
                trie.step(n, c, &mut |m| next.push(m));
            }
            nodes = next;
        }
        nodes
    }

    #[test]
    fn exact_keyword_reaches_its_match() {
        let mut trie = Trie::default();
        trie.insert(&[Symbol::Char('h'), Symbol::Char('i')], 7);
        assert_eq!(trie.matches(walk(&trie, "hi")[0]), [7]);
    }

    #[test]
    fn folded_keyword_ignores_case() {
        let mut trie = Trie::default();
        trie.insert(&[Symbol::FoldedChar('h'), Symbol::FoldedChar('i')], 1);
        assert_eq!(trie.matches(walk(&trie, "HI")[0]), [1]);
    }

    #[test]
    fn prefix_keyword_keeps_its_children() {
        let mut trie = Trie::default();
        trie.insert(&[Symbol::Char('a')], 0);
        trie.insert(&[Symbol::Char('a'), Symbol::Char('b')], 1);
        assert_eq!(
            (
                trie.matches(walk(&trie, "a")[0]),
                trie.matches(walk(&trie, "ab")[0])
            ),
            (&[0][..], &[1][..])
        );
    }

    #[test]
    fn depth_is_the_longest_path() {
        let mut trie = Trie::default();
        trie.insert(
            &[Symbol::Separator, Symbol::Char('a'), Symbol::Separator],
            0,
        );
        assert_eq!(trie.depth(), 3);
    }
}
