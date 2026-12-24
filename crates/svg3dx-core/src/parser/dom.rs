use indexmap::IndexMap;

/// Historical draft 0.1 URI (not evaluated by this crate; kept for diagnostics).
pub const S3DX_NS_0_1: &str = "urn:s3dx:draft:0.1";
/// Current draft namespace (frame-first primitives, animate, math expr, …).
pub const S3DX_NS_0_2: &str = "urn:s3dx:draft:0.2";
/// Alias for the current draft URI.
pub const S3DX_NS: &str = S3DX_NS_0_2;
pub const SVG_NS: &str = "http://www.w3.org/2000/svg";

pub fn is_s3dx_namespace(uri: &str) -> bool {
    uri == S3DX_NS_0_2
}

#[derive(Debug, Clone)]
pub struct Document {
    /// Whether 3D evaluation is enabled (`urn:s3dx:draft:0.2` bound on the root).
    pub svg3d: bool,
    /// Bound `xmlns:s3dx` URI when present (expected `urn:s3dx:draft:0.2`).
    pub s3dx_ns: String,
    pub root: Element,
    /// id → element index path into the tree (for <s3dx:use> resolution).
    pub id_index: IndexMap<String, Vec<usize>>,
    pub class_rules: IndexMap<String, IndexMap<String, String>>,
    /// Root-level namespace declarations: prefix → URI.
    /// Empty-string key is the default `xmlns` (usually SVG).
    pub xmlns: IndexMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct Element {
    pub ns: Namespace,
    pub name: String,
    /// Namespace URI when known (required for faithful foreign-ns serialize).
    pub ns_uri: Option<String>,
    /// XML prefix when known (`acme` for `acme:nozzle`); `None` for default/unprefixed.
    pub prefix: Option<String>,
    pub attrs: IndexMap<String, String>,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone)]
pub enum Node {
    Element(Element),
    Text(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Namespace {
    Svg,
    S3dx,
    Other,
}

impl Element {
    pub fn new(ns: Namespace, name: impl Into<String>) -> Self {
        let name = name.into();
        let (ns_uri, prefix) = match ns {
            Namespace::Svg => (Some(SVG_NS.to_string()), None),
            Namespace::S3dx => (Some(S3DX_NS_0_2.to_string()), Some("s3dx".to_string())),
            Namespace::Other => (None, None),
        };
        Self {
            ns,
            name,
            ns_uri,
            prefix,
            attrs: IndexMap::new(),
            children: Vec::new(),
        }
    }

    pub fn svg(name: impl Into<String>) -> Self {
        Self::new(Namespace::Svg, name)
    }

    pub fn s3dx(name: impl Into<String>) -> Self {
        Self::new(Namespace::S3dx, name)
    }

    pub fn foreign(uri: impl Into<String>, prefix: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            ns: Namespace::Other,
            name: name.into(),
            ns_uri: Some(uri.into()),
            prefix: Some(prefix.into()),
            attrs: IndexMap::new(),
            children: Vec::new(),
        }
    }

    pub fn with_attr(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.attrs.insert(name.into(), value.into());
        self
    }

    pub fn with_child(mut self, child: Element) -> Self {
        self.children.push(Node::Element(child));
        self
    }

    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.children.push(Node::Text(text.into()));
        self
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.get(name).map(|s| s.as_str())
    }

    /// Namespaced s3dx attribute (e.g. `s3dx:transform`), stored as `s3dx:{local}`.
    pub fn s3dx_attr(&self, local: &str) -> Option<&str> {
        self.attr(&format!("s3dx:{local}"))
    }

    pub fn id(&self) -> Option<&str> {
        self.attr("id")
    }

    pub fn classes(&self) -> Vec<String> {
        self.attr("class")
            .map(|c| {
                c.split_whitespace()
                    .map(|s| s.to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn is_s3dx(&self, local: &str) -> bool {
        self.ns == Namespace::S3dx && self.name == local
    }

    pub fn is_svg(&self, local: &str) -> bool {
        self.ns == Namespace::Svg && self.name == local
    }

    pub fn child_elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            _ => None,
        })
    }

    pub fn child_elements_mut(&mut self) -> impl Iterator<Item = &mut Element> {
        self.children.iter_mut().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            _ => None,
        })
    }

    /// Concatenated direct text-node children (not nested element text).
    pub fn text_content(&self) -> String {
        let mut buf = String::new();
        for child in &self.children {
            if let Node::Text(t) = child {
                buf.push_str(t);
            }
        }
        buf
    }
}

impl Document {
    pub fn find_by_id(&self, id: &str) -> Option<&Element> {
        let path = self.id_index.get(id)?;
        let mut cur = &self.root;
        for (i, &idx) in path.iter().enumerate() {
            let child = cur.children.get(idx)?;
            match child {
                Node::Element(e) => {
                    if i + 1 == path.len() {
                        return Some(e);
                    }
                    cur = e;
                }
                _ => return None,
            }
        }
        None
    }

    /// Rebuild [`Self::id_index`] after structural edits.
    pub fn reindex_ids(&mut self) {
        self.id_index.clear();
        index_ids(&self.root, &mut Vec::new(), &mut self.id_index);
    }
}

pub(crate) fn index_ids(el: &Element, path: &mut Vec<usize>, index: &mut IndexMap<String, Vec<usize>>) {
    if let Some(id) = el.id() {
        index.insert(id.to_string(), path.clone());
    }
    for (i, child) in el.children.iter().enumerate() {
        if let Node::Element(e) = child {
            path.push(i);
            index_ids(e, path, index);
            path.pop();
        }
    }
}
