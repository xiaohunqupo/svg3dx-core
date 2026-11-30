//! Serialize svg3dx DOM back to XML text.

use indexmap::IndexMap;

use crate::parser::{Document, Element, Namespace, Node, SVG_NS};

/// Serialize a document to svg3dx XML (UTF-8 text, no XML declaration).
pub fn serialize_xml(doc: &Document) -> String {
    let mut out = String::new();
    write_element(&mut out, &doc.root, doc, 0, true);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn write_element(out: &mut String, el: &Element, doc: &Document, depth: usize, is_root: bool) {
    let indent = "  ".repeat(depth);
    out.push_str(&indent);
    out.push('<');
    out.push_str(&qualified_name(el));

    if is_root {
        write_root_ns_attrs(out, doc);
        if doc.svg3d {
            // Prefer authored svg3d when present; otherwise emit true.
            if el.attr("svg3d").is_none() {
                out.push_str(" svg3d=\"true\"");
            }
        }
    }

    for (key, value) in &el.attrs {
        if is_root && (key == "xmlns" || key.starts_with("xmlns:")) {
            continue; // emitted from doc.xmlns
        }
        out.push(' ');
        out.push_str(&attr_name_for_serialize(key, doc));
        out.push_str("=\"");
        out.push_str(&escape_attr(value));
        out.push('"');
    }

    let has_element_child = el.children.iter().any(|n| matches!(n, Node::Element(_)));
    let has_text = el.children.iter().any(|n| matches!(n, Node::Text(_)));

    if el.children.is_empty() {
        out.push_str("/>\n");
        return;
    }

    out.push('>');
    if has_element_child {
        out.push('\n');
        for child in &el.children {
            match child {
                Node::Element(c) => write_element(out, c, doc, depth + 1, false),
                Node::Text(t) => {
                    let trimmed = t.trim();
                    if !trimmed.is_empty() {
                        out.push_str(&"  ".repeat(depth + 1));
                        out.push_str(&escape_text(trimmed));
                        out.push('\n');
                    }
                }
            }
        }
        out.push_str(&indent);
        out.push_str("</");
        out.push_str(&qualified_name(el));
        out.push_str(">\n");
    } else if has_text {
        // Inline text (e.g. <style>…</style>)
        for child in &el.children {
            if let Node::Text(t) = child {
                out.push_str(&escape_text(t));
            }
        }
        out.push_str("</");
        out.push_str(&qualified_name(el));
        out.push_str(">\n");
    } else {
        out.push_str("</");
        out.push_str(&qualified_name(el));
        out.push_str(">\n");
    }
}

fn write_root_ns_attrs(out: &mut String, doc: &Document) {
    let mut xmlns = doc.xmlns.clone();
    if !xmlns.contains_key("") {
        xmlns.insert(String::new(), SVG_NS.to_string());
    }
    if !xmlns.values().any(|u| u == &doc.s3dx_ns) {
        xmlns.insert("s3dx".to_string(), doc.s3dx_ns.clone());
    } else if !xmlns.contains_key("s3dx") {
        // Ensure the conventional prefix exists even if URI was under another prefix.
        xmlns.insert("s3dx".to_string(), doc.s3dx_ns.clone());
    }

    // Stable order: default xmlns, then s3dx, then others alphabetically.
    if let Some(uri) = xmlns.get("") {
        out.push_str(" xmlns=\"");
        out.push_str(&escape_attr(uri));
        out.push('"');
    }
    if let Some(uri) = xmlns.get("s3dx") {
        out.push_str(" xmlns:s3dx=\"");
        out.push_str(&escape_attr(uri));
        out.push('"');
    }
    let mut keys: Vec<_> = xmlns
        .keys()
        .filter(|k| !k.is_empty() && k.as_str() != "s3dx")
        .cloned()
        .collect();
    keys.sort();
    for key in keys {
        if let Some(uri) = xmlns.get(&key) {
            out.push_str(" xmlns:");
            out.push_str(&key);
            out.push_str("=\"");
            out.push_str(&escape_attr(uri));
            out.push('"');
        }
    }
}

fn qualified_name(el: &Element) -> String {
    match el.ns {
        Namespace::S3dx => format!("s3dx:{}", el.name),
        Namespace::Svg => el.name.clone(),
        Namespace::Other => {
            if let Some(prefix) = el.prefix.as_deref().filter(|p| !p.is_empty()) {
                format!("{}:{}", prefix, el.name)
            } else {
                el.name.clone()
            }
        }
    }
}

fn attr_name_for_serialize(key: &str, doc: &Document) -> String {
    if let Some(rest) = key.strip_prefix('{') {
        if let Some((uri, local)) = rest.split_once('}') {
            if let Some(prefix) = prefix_for_uri(doc, uri) {
                return format!("{prefix}:{local}");
            }
            // Fallback: write Clark notation as last resort (still round-trips via parse).
            return format!("{{{uri}}}{local}");
        }
    }
    key.to_string()
}

fn prefix_for_uri(doc: &Document, uri: &str) -> Option<String> {
    if uri == SVG_NS {
        return None;
    }
    if uri == doc.s3dx_ns || crate::parser::is_s3dx_namespace(uri) {
        return Some("s3dx".to_string());
    }
    for (prefix, u) in &doc.xmlns {
        if u == uri && !prefix.is_empty() {
            return Some(prefix.clone());
        }
    }
    None
}

fn escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            _ => out.push(c),
        }
    }
    out
}

/// Format [`Document::class_rules`] as a `<style>` body.
pub fn format_class_rules_css(rules: &IndexMap<String, IndexMap<String, String>>) -> String {
    let mut parts = Vec::new();
    for (key, props) in rules {
        if props.is_empty() {
            continue;
        }
        let selector = if key == ":root" {
            ":root".to_string()
        } else {
            format!(".{key}")
        };
        let mut body = String::new();
        for (name, value) in props {
            body.push_str("\n      ");
            body.push_str(name);
            body.push_str(": ");
            body.push_str(value);
            body.push(';');
        }
        body.push_str("\n    ");
        parts.push(format!("{selector} {{{body}}}"));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("\n    {}\n  ", parts.join("\n    "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_xml;
    use crate::{parse_and_evaluate, parse_and_evaluate_with, EvalOptions};

    #[test]
    fn roundtrip_box_evaluates() {
        let src = r##"<svg svg3d="true" xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="g1">
              <s3dx:box length="1" width="2" height="3"
                        lengthVec="1 0 0" widthVec="0 1 0"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#g1"/>
          </s3dx:model>
        </svg>"##;
        let doc = parse_xml(src).unwrap();
        let xml = serialize_xml(&doc);
        let a = parse_and_evaluate(src).unwrap();
        let b = parse_and_evaluate(&xml).unwrap();
        assert_eq!(a.instructions.len(), b.instructions.len());
        assert!(a.warnings.is_empty() && b.warnings.is_empty());
    }

    #[test]
    fn foreign_metadata_roundtrips() {
        let src = r##"<svg svg3d="true" xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.1"
             xmlns:acme="urn:acme:equipment:1.0">
          <metadata>
            <acme:profile version="1.0"/>
          </metadata>
          <defs>
            <g id="g">
              <s3dx:box length="1" width="1" height="1"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#g"/>
          </s3dx:model>
        </svg>"##;
        let doc = parse_xml(src).unwrap();
        let xml = serialize_xml(&doc);
        let again = parse_xml(&xml).unwrap();
        let profile = again
            .root
            .child_elements()
            .find(|e| e.is_svg("metadata"))
            .unwrap()
            .child_elements()
            .find(|e| e.name == "profile")
            .unwrap();
        assert_eq!(profile.ns_uri.as_deref(), Some("urn:acme:equipment:1.0"));
        let _ = parse_and_evaluate_with(&xml, EvalOptions::default()).unwrap();
    }
}
