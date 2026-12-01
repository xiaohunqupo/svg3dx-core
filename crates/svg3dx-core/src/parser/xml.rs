use indexmap::IndexMap;
use roxmltree::{Document as XmlDoc, Node};

use super::dom::{
    index_ids, is_s3dx_namespace, Document, Element, Namespace, Node as DomNode, S3DX_NS_0_2,
    SVG_NS,
};
use crate::error::{Error, Result};

pub fn parse_xml(input: &str) -> Result<Document> {
    let xml = XmlDoc::parse(input).map_err(|e| Error::Xml(e.to_string()))?;
    let root_node = xml.root_element();
    if root_node.tag_name().name() != "svg" {
        return Err(Error::NotSvg);
    }

    let mut xmlns = IndexMap::new();
    for ns in root_node.namespaces() {
        let prefix = ns.name().unwrap_or("").to_string();
        xmlns.insert(prefix, ns.uri().to_string());
    }
    // Fallback: some hosts put xmlns as attributes.
    for attr in root_node.attributes() {
        let name = attr.name();
        if name == "xmlns" {
            xmlns.entry(String::new()).or_insert_with(|| attr.value().to_string());
        } else if let Some(prefix) = name.strip_prefix("xmlns:") {
            xmlns
                .entry(prefix.to_string())
                .or_insert_with(|| attr.value().to_string());
        }
    }
    if !xmlns.contains_key("") {
        xmlns.insert(String::new(), SVG_NS.to_string());
    }

    // roxmltree stores xmlns declarations in `namespaces()`, not as normal attributes.
    let s3dx_bound = root_node
        .namespaces()
        .find_map(|ns| {
            let uri = ns.uri();
            if is_s3dx_namespace(uri) {
                Some(uri.to_string())
            } else {
                None
            }
        })
        .or_else(|| {
            root_node
                .attribute("xmlns:s3dx")
                .filter(|uri| is_s3dx_namespace(uri))
                .map(|uri| uri.to_string())
        });
    let s3dx_ns = s3dx_bound
        .clone()
        .unwrap_or_else(|| S3DX_NS_0_2.to_string());
    // Enablement is binding `urn:s3dx:draft:0.2` on the root (no legacy `svg3d` / 0.1).
    let svg3d = s3dx_bound.is_some();

    let class_rules = collect_class_rules(&root_node);
    let root = convert_element(root_node, &s3dx_ns)?;
    let mut doc = Document {
        svg3d,
        s3dx_ns,
        root,
        id_index: IndexMap::new(),
        class_rules,
        xmlns,
    };
    index_ids(&doc.root, &mut Vec::new(), &mut doc.id_index);
    Ok(doc)
}

fn convert_element(node: Node<'_, '_>, s3dx_ns: &str) -> Result<Element> {
    let tag_ns = node.tag_name().namespace();
    let (ns, ns_uri, prefix) = match tag_ns {
        Some(uri) if is_s3dx_namespace(uri) => (
            Namespace::S3dx,
            Some(uri.to_string()),
            Some("s3dx".to_string()),
        ),
        Some(SVG_NS) | None => (Namespace::Svg, Some(SVG_NS.to_string()), None),
        Some(uri) => {
            let prefix = node
                .lookup_prefix(uri)
                .map(|p| p.to_string())
                .or_else(|| {
                    // Prefer a prefix declared on this node / ancestors via namespaces().
                    node.namespaces()
                        .find(|n| n.uri() == uri)
                        .and_then(|n| n.name().map(|p| p.to_string()))
                });
            (Namespace::Other, Some(uri.to_string()), prefix)
        }
    };

    let mut attrs = IndexMap::new();
    for attr in node.attributes() {
        // Unprefixed attrs keep local names. s3dx-namespaced attrs (e.g. s3dx:transform)
        // are stored as `s3dx:{local}` so they never collide with SVG's `transform`.
        let key = match attr.namespace() {
            Some(uri) if is_s3dx_namespace(uri) => format!("s3dx:{}", attr.name()),
            None => attr.name().to_string(),
            Some(ns) => format!("{{{ns}}}{}", attr.name()),
        };
        attrs.insert(key, attr.value().to_string());
    }
    let mut children = Vec::new();
    for child in node.children() {
        if child.is_element() {
            children.push(DomNode::Element(convert_element(child, s3dx_ns)?));
        } else if child.is_text() {
            let t = child.text().unwrap_or("").to_string();
            if !t.trim().is_empty() {
                children.push(DomNode::Text(t));
            }
        }
    }
    let mut el = Element {
        ns,
        name: node.tag_name().name().to_string(),
        ns_uri,
        prefix,
        attrs,
        children,
    };
    // Keep s3dx URI aligned with document binding when missing.
    if el.ns == Namespace::S3dx && el.ns_uri.is_none() {
        el.ns_uri = Some(s3dx_ns.to_string());
    }
    Ok(el)
}

/// Simplified CSS subset: `:root` and `.classname` rules (custom props + presentation).
/// `:root` is stored under the sentinel key `":root"` and applied to the document root scope.
fn collect_class_rules(root: &Node<'_, '_>) -> IndexMap<String, IndexMap<String, String>> {
    let mut rules = IndexMap::new();
    collect_style_recursive(root, &mut rules);
    rules
}

fn collect_style_recursive(
    node: &Node<'_, '_>,
    rules: &mut IndexMap<String, IndexMap<String, String>>,
) {
    if node.is_element() && node.tag_name().name() == "style" {
        // Prefer concatenated child text (covers split text nodes); fall back to node.text().
        let mut buf = String::new();
        for c in node.children() {
            if c.is_text() {
                buf.push_str(c.text().unwrap_or(""));
            }
        }
        if buf.is_empty() {
            if let Some(text) = node.text() {
                buf.push_str(text);
            }
        }
        if !buf.is_empty() {
            parse_style_block(&buf, rules);
        }
    }
    for child in node.children() {
        if child.is_element() {
            collect_style_recursive(&child, rules);
        }
    }
}

pub(crate) fn parse_style_block(text: &str, rules: &mut IndexMap<String, IndexMap<String, String>>) {
    // strip comments
    let mut cleaned = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            while let Some(c2) = chars.next() {
                if c2 == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    break;
                }
            }
        } else {
            cleaned.push(c);
        }
    }

    let mut rest = cleaned.as_str();
    while let Some(open) = rest.find('{') {
        let selector = rest[..open].trim();
        rest = &rest[open + 1..];
        let close = match rest.find('}') {
            Some(i) => i,
            None => break,
        };
        let body = &rest[..close];
        rest = &rest[close + 1..];

        for sel in selector.split(',') {
            let sel = sel.trim();
            let key = if sel == ":root" {
                Some(":root".to_string())
            } else if let Some(class) = sel.strip_prefix('.') {
                if class
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
                {
                    Some(class.to_string())
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(key) = key {
                let props = parse_style_decls(body);
                let entry = rules.entry(key).or_default();
                for (k, v) in props {
                    entry.insert(k, v);
                }
            }
        }
    }
}

/// Parse CSS declarations; keep original property names (`--D`, `fill`, …).
pub(crate) fn parse_style_decls(body: &str) -> IndexMap<String, String> {
    let mut out = IndexMap::new();
    for decl in body.split(';') {
        let decl = decl.trim();
        if decl.is_empty() {
            continue;
        }
        let Some((name, value)) = decl.split_once(':') else {
            continue;
        };
        let name = name.trim();
        let value = value.trim();
        if name.is_empty() {
            continue;
        }
        out.insert(name.to_string(), value.to_string());
    }
    out
}

/// Collect text from a `<style>` DOM element.
pub fn style_element_text(el: &Element) -> String {
    let mut buf = String::new();
    for child in &el.children {
        if let DomNode::Text(t) = child {
            buf.push_str(t);
        }
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_draft_0_2_enabled_by_namespace_alone() {
        let doc = parse_xml(
            r##"<svg xmlns="http://www.w3.org/2000/svg"
                 xmlns:s3dx="urn:s3dx:draft:0.2">
               <s3dx:box length="1" width="1" height="1"/>
             </svg>"##,
        )
        .unwrap();
        assert!(doc.svg3d);
        assert_eq!(doc.s3dx_ns, "urn:s3dx:draft:0.2");
    }

    #[test]
    fn parse_draft_0_1_namespace_is_ignored() {
        let doc = parse_xml(
            r##"<svg xmlns="http://www.w3.org/2000/svg"
                 xmlns:s3dx="urn:s3dx:draft:0.1">
               <s3dx:box length="1" width="1" height="1"/>
             </svg>"##,
        )
        .unwrap();
        assert!(!doc.svg3d);
    }

    #[test]
    fn parse_without_s3dx_namespace_is_disabled() {
        let doc = parse_xml(
            r##"<svg xmlns="http://www.w3.org/2000/svg" svg3d="true">
               <rect width="1" height="1"/>
             </svg>"##,
        )
        .unwrap();
        assert!(!doc.svg3d);
    }

    #[test]
    fn parse_minimal() {
        let doc = parse_xml(
            r##"<svg xmlns="http://www.w3.org/2000/svg"
                 xmlns:s3dx="urn:s3dx:draft:0.2">
               <style>
                 :root { --H: 100; }
                 .tanks { --D: 200; --R: 50; }
               </style>
               <s3dx:box length="1" width="2" height="3"
                         s3dx:transform="matrix(1 0 0 0 1 0 0 0 1 10 0 0)"/>
             </svg>"##,
        )
        .unwrap();
        assert!(doc.svg3d);
        assert_eq!(
            doc.class_rules.get(":root").unwrap().get("--H").unwrap(),
            "100"
        );
        assert_eq!(
            doc.class_rules.get("tanks").unwrap().get("--D").unwrap(),
            "200"
        );
        let box_el = doc.root.child_elements().find(|e| e.is_s3dx("box")).unwrap();
        assert!(box_el.s3dx_attr("transform").is_some());
        assert!(box_el.attr("transform").is_none());
        assert!(doc.xmlns.contains_key("s3dx"));
    }

    #[test]
    fn foreign_ns_uri_preserved() {
        let doc = parse_xml(
            r##"<svg xmlns="http://www.w3.org/2000/svg"
                 xmlns:s3dx="urn:s3dx:draft:0.2"
                 xmlns:acme="urn:acme:equipment:1.0">
               <metadata>
                 <acme:profile version="1.0"/>
               </metadata>
             </svg>"##,
        )
        .unwrap();
        let meta = doc
            .root
            .child_elements()
            .find(|e| e.is_svg("metadata"))
            .unwrap();
        let profile = meta
            .child_elements()
            .find(|e| e.name == "profile")
            .unwrap();
        assert_eq!(profile.ns, Namespace::Other);
        assert_eq!(profile.ns_uri.as_deref(), Some("urn:acme:equipment:1.0"));
        assert_eq!(profile.prefix.as_deref(), Some("acme"));
        assert_eq!(
            doc.xmlns.get("acme").map(String::as_str),
            Some("urn:acme:equipment:1.0")
        );
    }
}
