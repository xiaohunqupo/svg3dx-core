//! Programmatic svg3dx document construction (default draft 0.2).

use indexmap::IndexMap;

use crate::parser::{
    Document, Element, Namespace, Node, S3DX_NS_0_2, SVG_NS,
};
use crate::writer::format_class_rules_css;

/// Fluent builder for svg3dx documents. Defaults to draft **0.2**.
#[derive(Debug, Clone)]
pub struct DocumentBuilder {
    s3dx_ns: String,
    svg3d: bool,
    xmlns: IndexMap<String, String>,
    class_rules: IndexMap<String, IndexMap<String, String>>,
    defs_children: Vec<Element>,
    root_children: Vec<Element>,
    models: Vec<Element>,
}

impl Default for DocumentBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl DocumentBuilder {
    pub fn new() -> Self {
        let mut xmlns = IndexMap::new();
        xmlns.insert(String::new(), SVG_NS.to_string());
        xmlns.insert("s3dx".to_string(), S3DX_NS_0_2.to_string());
        Self {
            s3dx_ns: S3DX_NS_0_2.to_string(),
            svg3d: true,
            xmlns,
            class_rules: IndexMap::new(),
            defs_children: Vec::new(),
            root_children: Vec::new(),
            models: Vec::new(),
        }
    }

    /// Override the s3dx namespace URI (defaults to draft 0.2).
    pub fn s3dx_ns(mut self, uri: impl Into<String>) -> Self {
        let uri = uri.into();
        self.s3dx_ns = uri.clone();
        self.xmlns.insert("s3dx".to_string(), uri);
        self
    }

    pub fn xmlns(mut self, prefix: impl Into<String>, uri: impl Into<String>) -> Self {
        self.xmlns.insert(prefix.into(), uri.into());
        self
    }

    /// Set a `:root` custom property (literal value).
    pub fn root_param(mut self, name: impl AsRef<str>, value: impl Into<String>) -> Self {
        let key = normalize_param_name(name.as_ref());
        self.class_rules
            .entry(":root".to_string())
            .or_default()
            .insert(key, value.into());
        self
    }

    /// Set properties on a class rule (key without leading `.`).
    pub fn class_param(
        mut self,
        class: impl Into<String>,
        name: impl AsRef<str>,
        value: impl Into<String>,
    ) -> Self {
        let key = normalize_param_name(name.as_ref());
        self.class_rules
            .entry(class.into())
            .or_default()
            .insert(key, value.into());
        self
    }

    /// Add a named group under `<defs>`.
    pub fn defs_group(mut self, id: impl Into<String>, children: Vec<Element>) -> Self {
        let mut g = Element::svg("g").with_attr("id", id.into());
        for child in children {
            g.children.push(Node::Element(child));
        }
        self.defs_children.push(g);
        self
    }

    /// Push an arbitrary element under `<defs>`.
    pub fn defs_child(mut self, el: Element) -> Self {
        self.defs_children.push(el);
        self
    }

    /// Push a root-level element (before models), e.g. materials / metadata / animate.
    pub fn root_child(mut self, el: Element) -> Self {
        self.root_children.push(el);
        self
    }

    /// Add `<s3dx:model>` referencing a defs group.
    pub fn model(
        mut self,
        id: impl Into<String>,
        href: impl AsRef<str>,
        active: bool,
    ) -> Self {
        let href = href.as_ref();
        let href = if href.starts_with('#') {
            href.to_string()
        } else {
            format!("#{href}")
        };
        let mut model = Element::s3dx("model")
            .with_attr("id", id.into())
            .with_attr("mode", "solid");
        if active {
            model = model.with_attr("active", "true");
        }
        model = model.with_child(Element::s3dx("use").with_attr("href", href));
        // Fix s3dx URI to builder binding.
        set_s3dx_uri_recursive(&mut model, &self.s3dx_ns);
        self.models.push(model);
        self
    }

    pub fn build(self) -> Document {
        let mut root = Element::svg("svg");

        if !self.class_rules.is_empty() {
            let css = format_class_rules_css(&self.class_rules);
            root.children
                .push(Node::Element(Element::svg("style").with_text(css)));
        }

        for mut child in self.root_children {
            set_s3dx_uri_recursive(&mut child, &self.s3dx_ns);
            root.children.push(Node::Element(child));
        }

        if !self.defs_children.is_empty() {
            let mut defs = Element::svg("defs");
            for mut child in self.defs_children {
                set_s3dx_uri_recursive(&mut child, &self.s3dx_ns);
                defs.children.push(Node::Element(child));
            }
            root.children.push(Node::Element(defs));
        }

        for model in self.models {
            root.children.push(Node::Element(model));
        }

        let mut doc = Document {
            svg3d: self.svg3d,
            s3dx_ns: self.s3dx_ns,
            root,
            id_index: IndexMap::new(),
            class_rules: self.class_rules,
            xmlns: self.xmlns,
        };
        doc.reindex_ids();
        doc
    }
}

fn normalize_param_name(name: &str) -> String {
    if name.starts_with("--") {
        name.to_string()
    } else {
        format!("--{name}")
    }
}

fn set_s3dx_uri_recursive(el: &mut Element, uri: &str) {
    if el.ns == Namespace::S3dx {
        el.ns_uri = Some(uri.to_string());
        if el.prefix.is_none() {
            el.prefix = Some("s3dx".to_string());
        }
    }
    for child in el.child_elements_mut() {
        set_s3dx_uri_recursive(child, uri);
    }
}

/// Convenience helpers for common primitives.
impl Element {
    pub fn box_prim(length: impl Into<String>, width: impl Into<String>, height: impl Into<String>) -> Self {
        Self::s3dx("box")
            .with_attr("length", length)
            .with_attr("width", width)
            .with_attr("height", height)
    }

    pub fn point(id: impl Into<String>, at: impl Into<String>) -> Self {
        Self::s3dx("point")
            .with_attr("id", id)
            .with_attr("at", at)
    }

    pub fn cylinder(
        diameter: impl Into<String>,
        bottom: impl Into<String>,
        top: impl Into<String>,
    ) -> Self {
        Self::s3dx("cylinder")
            .with_attr("diameter", diameter)
            .with_attr("bottomCenterPt", bottom)
            .with_attr("topCenterPt", top)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::writer::serialize_xml;
    use crate::parse_and_evaluate;

    #[test]
    fn builder_box_roundtrip() {
        let doc = DocumentBuilder::new()
            .root_param("H", "100")
            .defs_group(
                "main",
                vec![Element::box_prim("10", "20", "var(--H)")
                    .with_attr("lengthVec", "1 0 0")
                    .with_attr("widthVec", "0 1 0")],
            )
            .model("solid-view", "main", true)
            .build();
        assert_eq!(doc.s3dx_ns, S3DX_NS_0_2);
        let xml = serialize_xml(&doc);
        assert!(!xml.contains("svg3d="), "0.2 builder must not emit svg3d: {xml}");
        let result = parse_and_evaluate(&xml).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        assert!(!result.instructions.is_empty());
    }
}
