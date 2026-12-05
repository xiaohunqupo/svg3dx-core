//! Official svg3dx document optimize (structural cleanup + explicit-form exclusivity).

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::parser::xml::parse_style_block;
use crate::parser::{parse_xml, style_element_text, Document, Element, Namespace, Node};
use crate::writer::{format_class_rules_css, serialize_xml};

fn default_true() -> bool {
    true
}

/// Which optimize passes to run (all on by default).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OptimizeOptions {
    #[serde(default = "default_true")]
    pub remove_unset_uses: bool,
    #[serde(default = "default_true")]
    pub remove_unreferenced_groups: bool,
    #[serde(default = "default_true")]
    pub remove_empty_nodes: bool,
    #[serde(default = "default_true")]
    pub remove_unused_materials: bool,
    #[serde(default = "default_true")]
    pub remove_unused_params: bool,
    #[serde(default = "default_true")]
    pub remove_empty_styles: bool,
    #[serde(default = "default_true")]
    pub remove_invalid_classes: bool,
    #[serde(default = "default_true")]
    pub normalize_forms: bool,
}

impl Default for OptimizeOptions {
    fn default() -> Self {
        Self {
            remove_unset_uses: true,
            remove_unreferenced_groups: true,
            remove_empty_nodes: true,
            remove_unused_materials: true,
            remove_unused_params: true,
            remove_empty_styles: true,
            remove_invalid_classes: true,
            normalize_forms: true,
        }
    }
}

impl OptimizeOptions {
    pub fn any_enabled(&self) -> bool {
        self.remove_unset_uses
            || self.remove_unreferenced_groups
            || self.remove_empty_nodes
            || self.remove_unused_materials
            || self.remove_unused_params
            || self.remove_empty_styles
            || self.remove_invalid_classes
            || self.normalize_forms
    }
}

/// Counters for optimize passes (aligned with studio UI).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct OptimizeStats {
    pub removed_uses: u32,
    pub removed_groups: u32,
    pub removed_containers: u32,
    pub removed_materials: u32,
    pub removed_textures: u32,
    pub removed_params: u32,
    pub removed_styles: u32,
    pub removed_class_attrs: u32,
    pub removed_form_attrs: u32,
}

impl OptimizeStats {
    pub fn total_removed(&self) -> u32 {
        self.removed_uses
            + self.removed_groups
            + self.removed_containers
            + self.removed_materials
            + self.removed_textures
            + self.removed_params
            + self.removed_styles
            + self.removed_class_attrs
            + self.removed_form_attrs
    }

    pub fn changed(&self) -> bool {
        self.total_removed() > 0
    }
}

/// Parse → optimize → serialize (all passes).
pub fn optimize_xml(input: &str) -> Result<(String, OptimizeStats)> {
    optimize_xml_with(input, &OptimizeOptions::default())
}

/// Parse → optimize with selected passes → serialize.
pub fn optimize_xml_with(
    input: &str,
    opts: &OptimizeOptions,
) -> Result<(String, OptimizeStats)> {
    let mut doc = parse_xml(input)?;
    let stats = optimize_document_with(&mut doc, opts);
    Ok((serialize_xml(&doc), stats))
}

/// In-place document optimize (all passes). Preserves metadata, foreign NS, and animations.
pub fn optimize_document(doc: &mut Document) -> OptimizeStats {
    optimize_document_with(doc, &OptimizeOptions::default())
}

/// In-place document optimize with selected passes.
pub fn optimize_document_with(doc: &mut Document, opts: &OptimizeOptions) -> OptimizeStats {
    let mut stats = OptimizeStats::default();
    if !opts.any_enabled() {
        return stats;
    }

    // 1. Unset <s3dx:use>
    if opts.remove_unset_uses {
        remove_unset_uses(&mut doc.root, &mut stats);
    }

    // 2. Unreferenced top-level defs <g id>
    if opts.remove_unreferenced_groups {
        for _ in 0..32 {
            let before = stats.removed_groups;
            remove_unreferenced_defs_groups(doc, &mut stats);
            if stats.removed_groups == before {
                break;
            }
        }
    }

    // 3. Empty containers then empty groups (iterate)
    if opts.remove_empty_nodes {
        for _ in 0..64 {
            let before = (stats.removed_containers, stats.removed_groups);
            remove_empty_containers(&mut doc.root, &mut stats);
            remove_empty_groups(&mut doc.root, &mut stats);
            if (stats.removed_containers, stats.removed_groups) == before {
                break;
            }
        }
    }

    // Groups that lost their last use may now be unreferenced
    if opts.remove_unreferenced_groups {
        for _ in 0..32 {
            let before = stats.removed_groups;
            remove_unreferenced_defs_groups(doc, &mut stats);
            if stats.removed_groups == before {
                break;
            }
        }
    }

    // 4. Unused materials / textures & params
    if opts.remove_unused_materials {
        remove_unused_materials(&mut doc.root, &mut stats);
        remove_unused_textures(&mut doc.root, &mut stats);
    }
    if opts.remove_unused_params {
        remove_unused_params(doc, &mut stats);
    }

    // 5. Empty style rules (+ empty <style>)
    if opts.remove_empty_styles {
        remove_empty_style_rules(doc, &mut stats);
    }

    // 6. Invalid class tokens
    if opts.remove_invalid_classes {
        remove_invalid_class_attrs(&mut doc.root, &doc.class_rules, &mut stats);
    }

    // 7–8. Sweep → child path + explicit form exclusivity (no reverse inference)
    if opts.normalize_forms {
        normalize_sweep_child_paths(&mut doc.root, &mut stats);
        normalize_explicit_forms(&mut doc.root, &mut stats);
    }

    doc.reindex_ids();
    rebuild_class_rules(doc);
    stats
}

const EMPTY_CONTAINER_NAMES: &[&str] = &[
    "bool-union",
    "bool-subtract",
    "bool-intersect",
    "if",
    "if-not",
    "loop-points",
    "loop-range",
];

fn remove_unset_uses(el: &mut Element, stats: &mut OptimizeStats) {
    el.children.retain(|n| match n {
        Node::Element(e) if e.is_s3dx("use") => {
            let href = e
                .attr("href")
                .or_else(|| e.attr("xlink:href"))
                .unwrap_or("")
                .trim()
                .trim_start_matches('#');
            if href.is_empty() {
                stats.removed_uses += 1;
                false
            } else {
                true
            }
        }
        _ => true,
    });
    for child in el.child_elements_mut() {
        remove_unset_uses(child, stats);
    }
}

fn collect_use_hrefs(el: &Element, out: &mut std::collections::HashSet<String>) {
    if el.is_s3dx("use") {
        if let Some(href) = el.attr("href").or_else(|| el.attr("xlink:href")) {
            let bare = href.trim().trim_start_matches('#');
            if !bare.is_empty() {
                out.insert(bare.to_string());
            }
        }
    }
    for child in el.child_elements() {
        collect_use_hrefs(child, out);
    }
}

fn collect_subtree_ids(el: &Element, out: &mut std::collections::HashSet<String>) {
    if let Some(id) = el.id() {
        out.insert(id.to_string());
    }
    for child in el.child_elements() {
        collect_subtree_ids(child, out);
    }
}

fn remove_unreferenced_defs_groups(doc: &mut Document, stats: &mut OptimizeStats) {
    let mut use_hrefs = std::collections::HashSet::new();
    collect_use_hrefs(&doc.root, &mut use_hrefs);

    let Some(defs) = doc
        .root
        .children
        .iter_mut()
        .find_map(|n| match n {
            Node::Element(e) if e.is_svg("defs") => Some(e),
            _ => None,
        })
    else {
        return;
    };

    defs.children.retain(|n| match n {
        Node::Element(e) if e.is_svg("g") => {
            let mut ids = std::collections::HashSet::new();
            collect_subtree_ids(e, &mut ids);
            let kept_by_use = e
                .id()
                .map(|id| use_hrefs.contains(id))
                .unwrap_or(false);
            if kept_by_use {
                true
            } else {
                stats.removed_groups += 1;
                false
            }
        }
        _ => true,
    });
}

fn is_effectively_empty(el: &Element) -> bool {
    !el.children.iter().any(|n| match n {
        Node::Element(_) => true,
        Node::Text(t) => !t.trim().is_empty(),
    })
}

fn remove_empty_containers(el: &mut Element, stats: &mut OptimizeStats) {
    el.children.retain(|n| match n {
        Node::Element(e)
            if e.ns == Namespace::S3dx && EMPTY_CONTAINER_NAMES.contains(&e.name.as_str()) =>
        {
            if is_effectively_empty(e) {
                stats.removed_containers += 1;
                false
            } else {
                true
            }
        }
        _ => true,
    });
    for child in el.child_elements_mut() {
        remove_empty_containers(child, stats);
    }
}

fn remove_empty_groups(el: &mut Element, stats: &mut OptimizeStats) {
    // Depth-first so nested empties clear first.
    for child in el.child_elements_mut() {
        remove_empty_groups(child, stats);
    }
    el.children.retain(|n| match n {
        Node::Element(e) if e.is_svg("g") && is_effectively_empty(e) => {
            stats.removed_groups += 1;
            false
        }
        _ => true,
    });
}

fn collect_used_material_ids(el: &Element, out: &mut std::collections::HashSet<String>) {
    for (k, v) in &el.attrs {
        if k == "material" || k == "--material" {
            if let Some(id) = parse_url_hash(v) {
                out.insert(id);
            }
        }
    }
    for child in el.child_elements() {
        collect_used_material_ids(child, out);
    }
}

fn parse_url_hash(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let rest = raw.strip_prefix("url(")?.trim().trim_end_matches(')').trim();
    let id = rest.strip_prefix('#')?.trim();
    if id.is_empty() {
        None
    } else {
        Some(id.to_string())
    }
}

const MATERIAL_MAP_ATTRS: &[&str] = &[
    "colorMap",
    "metalnessMap",
    "roughnessMap",
    "emissiveMap",
    "normalMap",
    "occlusionMap",
    "ormMap",
];

fn remove_unused_materials(root: &mut Element, stats: &mut OptimizeStats) {
    let mut used = std::collections::HashSet::new();
    collect_used_material_ids(root, &mut used);
    // Also scan style text for --material: url(#…)
    walk_style_text(root, &mut |css| {
        for cap in CssVarMaterialIter::new(css) {
            used.insert(cap);
        }
    });

    for child in root.child_elements_mut() {
        if child.is_s3dx("materials") {
            child.children.retain(|n| match n {
                Node::Element(e) if e.is_s3dx("material") => {
                    if let Some(id) = e.id() {
                        if !used.contains(id) {
                            stats.removed_materials += 1;
                            return false;
                        }
                    }
                    true
                }
                _ => true,
            });
        }
    }
    // Drop empty materials blocks
    root.children.retain(|n| match n {
        Node::Element(e) if e.is_s3dx("materials") && is_effectively_empty(e) => false,
        _ => true,
    });
}

fn collect_used_texture_ids(root: &Element, out: &mut std::collections::HashSet<String>) {
    for child in root.child_elements() {
        if child.is_s3dx("materials") {
            for mat in child.child_elements() {
                if !mat.is_s3dx("material") {
                    continue;
                }
                for attr in MATERIAL_MAP_ATTRS {
                    if let Some(v) = mat.attr(attr) {
                        if let Some(id) = parse_url_hash(v) {
                            out.insert(id);
                        }
                    }
                }
            }
        }
        if child.is_s3dx("textures") {
            for tex in child.child_elements() {
                if !tex.is_s3dx("texture") {
                    continue;
                }
                if let Some(src) = tex.attr("source") {
                    if let Some(id) = parse_url_hash(src) {
                        out.insert(id);
                    }
                }
            }
        }
    }
}

fn remove_unused_textures(root: &mut Element, stats: &mut OptimizeStats) {
    let mut used = std::collections::HashSet::new();
    collect_used_texture_ids(root, &mut used);
    // Keep textures referenced by other textures (normal-from-height source).
    let mut growing = true;
    while growing {
        growing = false;
        for child in root.child_elements() {
            if !child.is_s3dx("textures") {
                continue;
            }
            for tex in child.child_elements() {
                if !tex.is_s3dx("texture") {
                    continue;
                }
                let Some(id) = tex.id() else { continue };
                if !used.contains(id) {
                    continue;
                }
                if let Some(src) = tex.attr("source") {
                    if let Some(sid) = parse_url_hash(src) {
                        if used.insert(sid) {
                            growing = true;
                        }
                    }
                }
            }
        }
    }

    for child in root.child_elements_mut() {
        if child.is_s3dx("textures") {
            child.children.retain(|n| match n {
                Node::Element(e) if e.is_s3dx("texture") => {
                    if let Some(id) = e.id() {
                        if !used.contains(id) {
                            stats.removed_textures += 1;
                            return false;
                        }
                    }
                    true
                }
                _ => true,
            });
        }
    }
    root.children.retain(|n| match n {
        Node::Element(e) if e.is_s3dx("textures") && is_effectively_empty(e) => false,
        _ => true,
    });
}

struct CssVarMaterialIter<'a> {
    rest: &'a str,
}

impl<'a> CssVarMaterialIter<'a> {
    fn new(css: &'a str) -> Self {
        Self { rest: css }
    }
}

impl Iterator for CssVarMaterialIter<'_> {
    type Item = String;
    fn next(&mut self) -> Option<Self::Item> {
        while let Some(idx) = self.rest.find("--material") {
            self.rest = &self.rest[idx + "--material".len()..];
            let Some(colon) = self.rest.find(':') else {
                continue;
            };
            self.rest = &self.rest[colon + 1..];
            if let Some(id) = parse_url_hash(self.rest.split(';').next().unwrap_or("").trim()) {
                return Some(id);
            }
        }
        None
    }
}

fn walk_style_text(el: &Element, f: &mut dyn FnMut(&str)) {
    if el.is_svg("style") {
        f(&style_element_text(el));
    }
    for child in el.child_elements() {
        walk_style_text(child, f);
    }
}

fn collect_var_refs_in_str(s: &str, out: &mut std::collections::HashSet<String>) {
    let mut rest = s;
    while let Some(idx) = rest.find("var(") {
        rest = &rest[idx + 4..];
        let end = rest.find(')').unwrap_or(rest.len());
        let inner = rest[..end].trim();
        rest = if end < rest.len() { &rest[end + 1..] } else { "" };
        let name = inner.split(',').next().unwrap_or("").trim();
        if let Some(bare) = name.strip_prefix("--") {
            if !bare.is_empty() {
                out.insert(bare.to_string());
            }
        }
    }
}

fn collect_var_refs(el: &Element, out: &mut std::collections::HashSet<String>) {
    // `<s3dx:animate attributeName="--H">` counts as using `--H`.
    if el.is_s3dx("animate") || el.is_s3dx("animateTransform") {
        if let Some(name) = el.attr("attributeName") {
            let name = name.trim();
            if let Some(bare) = name.strip_prefix("--") {
                if !bare.is_empty() {
                    out.insert(bare.to_string());
                }
            }
        }
    }
    for v in el.attrs.values() {
        collect_var_refs_in_str(v, out);
    }
    for child in &el.children {
        match child {
            Node::Element(e) => collect_var_refs(e, out),
            Node::Text(t) => collect_var_refs_in_str(t, out),
        }
    }
}

fn remove_unused_params(doc: &mut Document, stats: &mut OptimizeStats) {
    for _ in 0..32 {
        let mut used = std::collections::HashSet::new();
        collect_var_refs(&doc.root, &mut used);
        // Params referenced from other param values
        for props in doc.class_rules.values() {
            for v in props.values() {
                collect_var_refs_in_str(v, &mut used);
            }
        }

        let mut removed = 0u32;
        for props in doc.class_rules.values_mut() {
            props.retain(|k, _| {
                if let Some(bare) = k.strip_prefix("--") {
                    if !used.contains(bare) {
                        removed += 1;
                        return false;
                    }
                }
                true
            });
        }
        if removed == 0 {
            break;
        }
        stats.removed_params += removed;
        sync_style_elements_from_rules(doc);
    }
}

/// Write merged `class_rules` into a single root `<style>`; drop extra/empty style blocks.
fn sync_style_elements_from_rules(doc: &mut Document) {
    let css = format_class_rules_css(&doc.class_rules);
    let style_indices: Vec<usize> = doc
        .root
        .children
        .iter()
        .enumerate()
        .filter_map(|(i, n)| match n {
            Node::Element(e) if e.is_svg("style") => Some(i),
            _ => None,
        })
        .collect();

    if css.is_empty() {
        // Remove all root <style> blocks.
        let mut i = 0;
        while i < doc.root.children.len() {
            match &doc.root.children[i] {
                Node::Element(e) if e.is_svg("style") => {
                    doc.root.children.remove(i);
                }
                _ => i += 1,
            }
        }
        return;
    }

    if style_indices.is_empty() {
        doc.root.children.insert(
            0,
            Node::Element(Element::svg("style").with_text(css)),
        );
        return;
    }

    // Keep first style, fill with merged CSS; remove the rest.
    let first = style_indices[0];
    if let Node::Element(style) = &mut doc.root.children[first] {
        style.children = vec![Node::Text(css)];
    }
    for &idx in style_indices.iter().skip(1).rev() {
        doc.root.children.remove(idx);
    }
}

fn remove_empty_style_rules(doc: &mut Document, stats: &mut OptimizeStats) {
    let before_len = doc.class_rules.len();
    doc.class_rules.retain(|_, props| !props.is_empty());
    let removed_rules = (before_len - doc.class_rules.len()) as u32;
    stats.removed_styles += removed_rules;
    sync_style_elements_from_rules(doc);
}

fn remove_invalid_class_attrs(
    el: &mut Element,
    rules: &IndexMap<String, IndexMap<String, String>>,
    stats: &mut OptimizeStats,
) {
    if let Some(class) = el.attr("class").map(|s| s.to_string()) {
        let tokens: Vec<&str> = class.split_whitespace().filter(|t| !t.is_empty()).collect();
        if !tokens.is_empty() {
            let kept: Vec<&str> = tokens
                .iter()
                .copied()
                .filter(|t| rules.contains_key(*t))
                .collect();
            if kept.len() != tokens.len() {
                stats.removed_class_attrs += 1;
                if kept.is_empty() {
                    el.attrs.shift_remove("class");
                } else {
                    el.attrs
                        .insert("class".to_string(), kept.join(" "));
                }
            }
        }
    }
    for child in el.child_elements_mut() {
        remove_invalid_class_attrs(child, rules, stats);
    }
}

fn normalize_sweep_child_paths(el: &mut Element, stats: &mut OptimizeStats) {
    if el.is_s3dx("sweep") {
        let has_path_child = el.child_elements().any(|c| c.is_s3dx("path"));
        if let Some(path_attr) = el.attrs.shift_remove("path") {
            if !has_path_child && !path_attr.trim().is_empty() {
                let path = Element::s3dx("path")
                    .with_attr("form", "polyline")
                    .with_attr("points", path_attr);
                el.children.push(Node::Element(path));
                stats.removed_form_attrs += 1;
            } else {
                stats.removed_form_attrs += 1;
            }
        }
        if el.attrs.shift_remove("form").is_some() {
            stats.removed_form_attrs += 1;
        }
    }
    for child in el.child_elements_mut() {
        normalize_sweep_child_paths(child, stats);
    }
}

fn normalize_explicit_forms(el: &mut Element, stats: &mut OptimizeStats) {
    if el.ns == Namespace::S3dx {
        match el.name.as_str() {
            "line" => strip_inactive_line(el, stats),
            "arc" => strip_inactive_arc(el, stats),
            "path" => strip_inactive_path(el, stats),
            "pipe" => strip_inactive_pipe(el, stats),
            _ => {}
        }
    }
    for child in el.child_elements_mut() {
        normalize_explicit_forms(child, stats);
    }
}

fn strip_inactive_line(el: &mut Element, stats: &mut OptimizeStats) {
    let Some(form) = el.attr("form").map(|s| s.trim().to_string()) else {
        return;
    };
    let inactive: &[&str] = match form.as_str() {
        "length" => &["from", "to"],
        "ends" => &["length"],
        _ => return,
    };
    for name in inactive {
        if el.attrs.shift_remove(*name).is_some() {
            stats.removed_form_attrs += 1;
        }
    }
}

fn strip_inactive_arc(el: &mut Element, stats: &mut OptimizeStats) {
    let Some(form) = el.attr("form").map(|s| s.trim().to_string()) else {
        return;
    };
    let inactive: &[&str] = match form.as_str() {
        "angles" => &["center", "from", "mid", "to", "major"],
        // ends: radius/mid unused; major selects major vs minor arc.
        "ends" => &["radius", "startAngle", "angle", "mid"],
        // three: circumcircle from from/mid/to.
        "three" => &["radius", "startAngle", "angle", "center", "major"],
        _ => return,
    };
    for name in inactive {
        if el.attrs.shift_remove(*name).is_some() {
            stats.removed_form_attrs += 1;
        }
    }
}

fn strip_inactive_path(el: &mut Element, stats: &mut OptimizeStats) {
    let Some(form) = el.attr("form").map(|s| s.trim().to_string()) else {
        return;
    };
    match form.as_str() {
        "polyline" => {
            let before = el.children.len();
            el.children.retain(|n| match n {
                Node::Element(e) if e.is_s3dx("line") || e.is_s3dx("arc") => false,
                _ => true,
            });
            stats.removed_form_attrs += (before - el.children.len()) as u32;
        }
        "segments" => {
            if el.attrs.shift_remove("points").is_some() {
                stats.removed_form_attrs += 1;
            }
        }
        _ => {}
    }
}

fn strip_inactive_pipe(el: &mut Element, stats: &mut OptimizeStats) {
    let Some(form) = el.attr("form").map(|s| s.trim().to_string()) else {
        return;
    };
    match form.as_str() {
        "inline" => {
            let before = el.children.len();
            el.children.retain(|n| match n {
                Node::Element(e) if e.is_s3dx("path") => false,
                _ => true,
            });
            stats.removed_form_attrs += (before - el.children.len()) as u32;
        }
        "child" => {
            if el.attrs.shift_remove("path").is_some() {
                stats.removed_form_attrs += 1;
            }
        }
        _ => {}
    }
}

fn rebuild_class_rules(doc: &mut Document) {
    let mut rules = IndexMap::new();
    for child in doc.root.child_elements() {
        if child.is_svg("style") {
            parse_style_block(&style_element_text(child), &mut rules);
        }
    }
    doc.class_rules = rules;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_and_evaluate;

    #[test]
    fn explicit_form_strips_inactive_attrs() {
        let src = r##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="g">
              <s3dx:arc form="angles" center="0 0 0" normal="0 0 1" radius="100"
                        startAngle="0" angle="90" from="1 0 0" to="0 1 0"/>
              <s3dx:arc form="ends" center="0 0 0" radius="100" startAngle="0"
                        angle="90" from="100 0 0" to="0 100 0"/>
              <s3dx:line form="length" length="100" from="0 0 0" to="50 0 0"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#g"/></s3dx:model>
        </svg>"##;
        let (xml, stats) = optimize_xml(src).unwrap();
        assert!(stats.removed_form_attrs >= 8);
        assert!(!xml.contains("from=\"1 0 0\""));
        assert!(xml.contains("from=\"100 0 0\""));
        assert!(xml.contains("startAngle"));
        assert!(xml.contains("length=\"100\""));
        // ends must not keep radius / startAngle / angle
        let ends = xml
            .split("<s3dx:arc")
            .find(|s| s.contains("form=\"ends\""))
            .unwrap_or("");
        assert!(!ends.contains("radius="));
        assert!(!ends.contains("startAngle"));
        assert!(!ends.contains("angle="));
    }

    #[test]
    fn missing_form_not_stripped() {
        let src = r##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="g">
              <s3dx:arc center="0 0 0" normal="0 0 1" radius="100"
                        startAngle="0" angle="90" from="1 0 0" to="0 1 0"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#g"/></s3dx:model>
        </svg>"##;
        let (xml, stats) = optimize_xml(src).unwrap();
        assert_eq!(stats.removed_form_attrs, 0);
        assert!(xml.contains("from="));
        assert!(xml.contains("startAngle"));
    }

    #[test]
    fn removes_unreferenced_defs_group() {
        let src = r##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="used"><s3dx:box length="1" width="1" height="1"/></g>
            <g id="unused"><s3dx:box length="2" width="2" height="2"/></g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#used"/></s3dx:model>
        </svg>"##;
        let (xml, stats) = optimize_xml(src).unwrap();
        assert!(stats.removed_groups >= 1);
        assert!(!xml.contains("id=\"unused\""));
        assert!(xml.contains("id=\"used\""));
        let _ = parse_and_evaluate(&xml).unwrap();
    }

    #[test]
    fn preserves_animate() {
        let src = r##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <style>:root { --H: 100; }</style>
          <s3dx:animate attributeName="--H" from="80" to="160" dur="2s" repeat="0"/>
          <defs>
            <g id="main">
              <s3dx:line from="0 0 0" to="100 0 0"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#main"/></s3dx:model>
        </svg>"##;
        let (xml, _) = optimize_xml(src).unwrap();
        assert!(xml.contains("s3dx:animate"));
        assert!(
            xml.contains("--H: 100") || xml.contains("--H:100"),
            "animate-only param must keep :root literal: {xml}"
        );
    }

    #[test]
    fn removes_unreferenced_point_only_group() {
        let src = r##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="anchors"><s3dx:point id="A" at="0 0 0"/></g>
            <g id="geom"><s3dx:line from="0 0 0" to="100 0 0"/></g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#geom"/></s3dx:model>
        </svg>"##;
        let (xml, stats) = optimize_xml(src).unwrap();
        assert!(stats.removed_groups >= 1);
        assert!(!xml.contains("id=\"anchors\""));
        assert!(xml.contains("id=\"geom\""));
    }

    #[test]
    fn animate_only_param_not_removed() {
        let src = r##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <style>:root { --H: 100; --UNUSED: 9; }</style>
          <s3dx:animate attributeName="--H" from="80" to="160" dur="2s" repeat="0"/>
          <defs>
            <g id="g"><s3dx:box length="1" width="1" height="10"/></g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#g"/></s3dx:model>
        </svg>"##;
        let (xml, stats) = optimize_xml(src).unwrap();
        assert!(stats.removed_params >= 1);
        assert!(!xml.contains("--UNUSED"));
        assert!(
            xml.contains("--H: 100") || xml.contains("--H:100"),
            "expected :root --H kept for animate: {xml}"
        );
    }

    #[test]
    fn merges_multiple_root_styles() {
        let src = r##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <style>:root { --H: 100; }</style>
          <style>.box { --W: 20; }</style>
          <defs>
            <g id="g" class="box">
              <s3dx:box length="var(--W)" width="var(--W)" height="var(--H)"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#g"/></s3dx:model>
        </svg>"##;
        let (xml, _) = optimize_xml(src).unwrap();
        let style_opens = xml.matches("<style").count();
        assert_eq!(style_opens, 1, "expected single merged style: {xml}");
        assert!(xml.contains("--H"));
        assert!(xml.contains("--W"));
    }

    #[test]
    fn removes_unused_param() {
        let src = r##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <style>
            :root { --H: 100; --UNUSED: 9; }
          </style>
          <defs>
            <g id="g"><s3dx:box length="1" width="1" height="var(--H)"/></g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#g"/></s3dx:model>
        </svg>"##;
        let (xml, stats) = optimize_xml(src).unwrap();
        assert!(stats.removed_params >= 1);
        assert!(!xml.contains("--UNUSED"));
        assert!(xml.contains("--H"));
    }

    #[test]
    fn options_can_skip_form_normalize() {
        let src = r##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="g">
              <s3dx:arc form="angles" center="0 0 0" normal="0 0 1" radius="100"
                        startAngle="0" angle="90" from="1 0 0" to="0 1 0"/>
            </g>
            <g id="unused"><s3dx:box length="2" width="2" height="2"/></g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#g"/></s3dx:model>
        </svg>"##;
        let mut opts = OptimizeOptions::default();
        opts.normalize_forms = false;
        let (xml, stats) = optimize_xml_with(src, &opts).unwrap();
        assert_eq!(stats.removed_form_attrs, 0);
        assert!(xml.contains("from="));
        assert!(stats.removed_groups >= 1);
        assert!(!xml.contains("id=\"unused\""));
    }
}
