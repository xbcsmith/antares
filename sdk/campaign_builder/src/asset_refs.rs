// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Finds which campaign assets are mentioned by campaign RON files.
//!
//! Textures and GLB models are referenced from many places: mesh definitions of
//! every kind (including their materials and LOD levels), terrain, items and
//! more. Deleting an asset because one kind of data does not mention it would
//! break another, so this module looks for quoted `"assets/..."` paths in every
//! RON file of the campaign.
//!
//! The search is textual on purpose. It also works for files that do not parse,
//! and it errs towards keeping a file: a path that only appears in a comment
//! still counts as a reference.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Prefix of every campaign-relative asset path.
const ASSET_PREFIX: &str = "assets/";

/// Returns every quoted `assets/...` path in `text`. A leading `./` is dropped.
///
/// # Examples
///
/// ```
/// use campaign_builder::asset_refs::quoted_asset_paths;
///
/// let text = r#"(texture_path: Some("assets/textures/oak.png"))"#;
/// assert_eq!(
///     quoted_asset_paths(text).collect::<Vec<_>>(),
///     vec!["assets/textures/oak.png"]
/// );
/// ```
pub fn quoted_asset_paths(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices(ASSET_PREFIX)
        .filter_map(move |(start, _)| {
            let before = &text[..start];
            if !(before.ends_with('"') || before.ends_with("\"./")) {
                return None;
            }
            let rest = &text[start..];
            rest.find('"').map(|end| &rest[..end])
        })
}

/// Maps each asset path mentioned in the campaign's RON files to the
/// campaign-relative files that mention it. Hidden directories and `target` are
/// not searched.
///
/// # Errors
///
/// Returns an error when a directory or RON file cannot be read. Callers that
/// delete files must not delete anything in that case.
///
/// # Examples
///
/// ```no_run
/// use campaign_builder::asset_refs::find_asset_references;
/// use std::path::Path;
///
/// let references = find_asset_references(Path::new("my_campaign"))?;
/// assert!(!references.contains_key("assets/unused.png"));
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn find_asset_references(
    campaign_dir: &Path,
) -> io::Result<HashMap<String, BTreeSet<PathBuf>>> {
    let mut references = HashMap::new();
    scan_directory(campaign_dir, campaign_dir, &mut references)?;
    Ok(references)
}

fn scan_directory(
    root: &Path,
    directory: &Path,
    references: &mut HashMap<String, BTreeSet<PathBuf>>,
) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        let name = path.file_name().and_then(|name| name.to_str());
        if path.is_dir() {
            if !name.is_some_and(|name| name.starts_with('.') || name == "target") {
                scan_directory(root, &path, references)?;
            }
        } else if path.extension().is_some_and(|ext| ext == "ron") {
            let bytes = fs::read(&path)?;
            let text = String::from_utf8_lossy(&bytes);
            let relative = path.strip_prefix(root).unwrap_or(&path);
            for asset in quoted_asset_paths(&text) {
                references
                    .entry(asset.to_string())
                    .or_default()
                    .insert(relative.to_path_buf());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_quoted_asset_paths_requires_opening_and_closing_quote() {
        let text = r#"// see assets/notes.png
            (a: "./assets/a.png", b: "assets/b.glb", c: "my_assets/c.png") "assets/open"#;

        let found: Vec<&str> = quoted_asset_paths(text).collect();

        assert_eq!(found, vec!["assets/a.png", "assets/b.glb"]);
    }

    #[test]
    fn test_find_asset_references_searches_every_ron_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("assets/items")).unwrap();
        fs::create_dir_all(dir.path().join(".backup")).unwrap();
        fs::write(
            dir.path().join("assets/items/broken.ron"),
            r#"(texture_path: Some("assets/textures/oak.png")"#,
        )
        .unwrap();
        fs::write(dir.path().join(".backup/old.ron"), r#""assets/old.png""#).unwrap();
        fs::write(dir.path().join("readme.md"), r#""assets/readme.png""#).unwrap();

        let references = find_asset_references(dir.path()).unwrap();

        assert_eq!(references.len(), 1);
        assert!(
            references["assets/textures/oak.png"].contains(Path::new("assets/items/broken.ron"))
        );
    }

    #[test]
    fn test_find_asset_references_missing_directory_is_an_error() {
        let dir = tempfile::tempdir().unwrap();

        assert!(find_asset_references(&dir.path().join("missing")).is_err());
    }
}
