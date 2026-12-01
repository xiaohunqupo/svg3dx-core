//! Document-relative asset `href` rules (draft §3.2.6 / package §).
//!
//! Relative references must stay under the document directory after
//! normalizing `.` / `..`. In-tree forms such as `assets/../assets2/x` are OK;
//! escaping forms such as `../assets/x` are unsupported.

/// Classification of an `s3dx:gltf` (or similar) `href`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetHrefKind {
    /// `https:`, `file:`, protocol-relative `//…`, etc. — host-defined fetch.
    AbsoluteOrRemote,
    /// Forbidden `data:` URI in this draft.
    DataUri,
    /// Relative path that stays under the document directory (normalized form).
    Relative(String),
    /// Relative path that would escape the document directory.
    EscapesDocumentDir,
    /// Empty / whitespace-only.
    Empty,
}

/// Classify and, for relative paths, normalize an asset `href`.
pub fn classify_asset_href(href: &str) -> AssetHrefKind {
    let trimmed = href.trim();
    if trimmed.is_empty() {
        return AssetHrefKind::Empty;
    }
    if trimmed.starts_with("data:") {
        return AssetHrefKind::DataUri;
    }
    if is_absolute_or_remote_iri(trimmed) {
        return AssetHrefKind::AbsoluteOrRemote;
    }
    // Origin-absolute `/…` is not document-relative (resolves outside the doc dir).
    if trimmed.starts_with('/') {
        return AssetHrefKind::EscapesDocumentDir;
    }
    match normalize_document_relative_path(trimmed) {
        Some(norm) => AssetHrefKind::Relative(norm),
        None => AssetHrefKind::EscapesDocumentDir,
    }
}

/// `true` when a relative `href` escapes the document directory (or is `/…`).
/// Absolute / remote / `data:` / empty → `false` (handled elsewhere).
pub fn relative_asset_href_escapes_document_dir(href: &str) -> bool {
    matches!(
        classify_asset_href(href),
        AssetHrefKind::EscapesDocumentDir
    )
}

fn is_absolute_or_remote_iri(s: &str) -> bool {
    if s.starts_with("//") {
        return true;
    }
    if let Some(i) = s.find(':') {
        let scheme = &s[..i];
        return !scheme.is_empty()
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    }
    false
}

/// Normalize a document-relative path. `None` if `..` would leave the document dir.
fn normalize_document_relative_path(path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            if parts.is_empty() {
                return None;
            }
            parts.pop();
            continue;
        }
        parts.push(part);
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_in_tree_dotdot() {
        assert_eq!(
            classify_asset_href("assets/../assets2/model.glb"),
            AssetHrefKind::Relative("assets2/model.glb".into())
        );
        assert_eq!(
            classify_asset_href("./assets/bunny.glb"),
            AssetHrefKind::Relative("assets/bunny.glb".into())
        );
    }

    #[test]
    fn rejects_escape_above_document() {
        assert_eq!(
            classify_asset_href("../assets/bunny.glb"),
            AssetHrefKind::EscapesDocumentDir
        );
        assert_eq!(
            classify_asset_href("assets/../../secret.glb"),
            AssetHrefKind::EscapesDocumentDir
        );
        assert_eq!(
            classify_asset_href("/assets/bunny.glb"),
            AssetHrefKind::EscapesDocumentDir
        );
    }

    #[test]
    fn absolute_and_data() {
        assert_eq!(
            classify_asset_href("https://example.com/a.glb"),
            AssetHrefKind::AbsoluteOrRemote
        );
        assert_eq!(
            classify_asset_href("data:model/gltf-binary,AAA"),
            AssetHrefKind::DataUri
        );
    }
}
