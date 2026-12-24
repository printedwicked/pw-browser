//! The document tree. Nodes live in one arena (`Dom::nodes`) and refer to each other by index.

pub type NodeId = usize;

#[derive(Debug, Clone, PartialEq)]
pub enum NodeData {
    Document,
    Element { tag: String, attrs: Vec<(String, String)> },
    Text(String),
    Comment(String),
}

#[derive(Debug, Clone)]
pub struct Node {
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub data: NodeData,
}

#[derive(Debug, Clone)]
pub struct Dom {
    pub nodes: Vec<Node>,
    /// It opened with a doctype, so lines are laid out by the book.
    pub strict: bool,
    /// Names of custom elements that scripts have defined.
    pub defined: std::collections::HashSet<String>,
}

impl Default for Dom {
    fn default() -> Self {
        Dom { nodes: vec![Node { parent: None, children: vec![], data: NodeData::Document }], strict: false, defined: Default::default() }
    }
}

impl Dom {
    pub const ROOT: NodeId = 0;

    pub fn append(&mut self, parent: NodeId, data: NodeData) -> NodeId {
        let id = self.nodes.len();
        self.nodes.push(Node { parent: Some(parent), children: vec![], data });
        self.nodes[parent].children.push(id);
        id
    }

    pub fn tag(&self, id: NodeId) -> Option<&str> {
        match &self.nodes[id].data {
            NodeData::Element { tag, .. } => Some(tag),
            _ => None,
        }
    }

    pub fn attr(&self, id: NodeId, name: &str) -> Option<&str> {
        match &self.nodes[id].data {
            NodeData::Element { attrs, .. } => attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()),
            _ => None,
        }
    }

    pub fn is_element(&self, id: NodeId) -> bool {
        matches!(self.nodes[id].data, NodeData::Element { .. })
    }

    pub fn has_class(&self, id: NodeId, class: &str) -> bool {
        self.attr(id, "class").map_or(false, |c| c.split_ascii_whitespace().any(|x| x == class))
    }

    /// Every node below `id`, in document order.
    pub fn descendants(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = vec![];
        let mut stack: Vec<NodeId> = self.nodes[id].children.iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            out.push(n);
            stack.extend(self.nodes[n].children.iter().rev().copied());
        }
        out
    }

    pub fn find_tag(&self, tag: &str) -> Vec<NodeId> {
        self.descendants(Self::ROOT).into_iter().filter(|&n| self.tag(n) == Some(tag)).collect()
    }

    /// Element siblings before `id`, nearest first.
    pub fn prev_elements(&self, id: NodeId) -> Vec<NodeId> {
        let Some(p) = self.nodes[id].parent else { return vec![] };
        let sibs = &self.nodes[p].children;
        let pos = sibs.iter().position(|&c| c == id).unwrap_or(0);
        sibs[..pos].iter().rev().copied().filter(|&c| self.is_element(c)).collect()
    }

    pub fn text_content(&self, id: NodeId) -> String {
        let mut s = String::new();
        if let NodeData::Text(t) = &self.nodes[id].data {
            s.push_str(t);
        }
        for n in self.descendants(id) {
            if let NodeData::Text(t) = &self.nodes[n].data {
                s.push_str(t);
            }
        }
        s
    }

    /// An indented outline, for debugging and tests.
    pub fn outline(&self, id: NodeId, depth: usize, out: &mut String) {
        let pad = "  ".repeat(depth);
        match &self.nodes[id].data {
            NodeData::Document => {}
            NodeData::Element { tag, attrs } => {
                out.push_str(&pad);
                out.push('<');
                out.push_str(tag);
                for (k, v) in attrs {
                    out.push_str(&format!(" {k}=\"{v}\""));
                }
                out.push_str(">\n");
            }
            NodeData::Text(t) => {
                let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
                if !t.is_empty() {
                    out.push_str(&format!("{pad}\"{t}\"\n"));
                }
            }
            NodeData::Comment(_) => {}
        }
        let next = if id == Self::ROOT { depth } else { depth + 1 };
        for &c in &self.nodes[id].children {
            self.outline(c, next, out);
        }
    }
}
