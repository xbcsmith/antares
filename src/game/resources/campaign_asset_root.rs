// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Dynamic campaign asset root and directory resources.
//!
//! Bevy's default `FileAssetReader` captures `BEVY_ASSET_ROOT` once during
//! startup, which prevents switching campaigns at runtime without mutating
//! process-global environment variables. [`CampaignAssetRoot`] and
//! [`DynamicCampaignAssetReader`] resolve all asset paths against a shared
//! `Arc<RwLock<PathBuf>>` so switching campaigns redirects `AssetServer`
//! cleanly and thread-safely.

use bevy::asset::io::file::FileAssetReader;
use bevy::asset::io::{AssetReader, AssetReaderError, PathStream, Reader, VecReader};
use bevy::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

/// Bevy resource tracking the filesystem root of the currently active campaign.
///
/// Shared with [`DynamicCampaignAssetReader`] so updating the active root via
/// [`CampaignAssetRoot::set`] immediately redirects subsequent asset loads to
/// the newly selected campaign directory.
///
/// # Examples
///
/// ```
/// use antares::game::resources::CampaignAssetRoot;
/// use std::path::PathBuf;
///
/// let root = CampaignAssetRoot::new(PathBuf::from("data/test_campaign"));
/// assert!(root.get().is_absolute());
/// assert!(root.get().ends_with("data/test_campaign"));
/// root.set(PathBuf::from("data"));
/// assert!(root.get().ends_with("data"));
/// ```
#[derive(Resource, Clone, Debug)]
pub struct CampaignAssetRoot {
    root: Arc<RwLock<PathBuf>>,
}

impl CampaignAssetRoot {
    /// Creates a new [`CampaignAssetRoot`] initialized to `initial_root`.
    pub fn new(initial_root: PathBuf) -> Self {
        Self {
            root: Arc::new(RwLock::new(canonicalize_or_abs(initial_root))),
        }
    }

    /// Returns a clone of the current campaign root path.
    pub fn get(&self) -> PathBuf {
        match self.root.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Updates the active campaign root path.
    pub fn set(&self, new_root: PathBuf) {
        let resolved = canonicalize_or_abs(new_root);
        match self.root.write() {
            Ok(mut guard) => *guard = resolved,
            Err(poisoned) => *poisoned.into_inner() = resolved,
        }
    }

    /// Creates a [`DynamicCampaignAssetReader`] backed by this shared root.
    pub fn reader(&self) -> DynamicCampaignAssetReader {
        DynamicCampaignAssetReader {
            root: Arc::clone(&self.root),
        }
    }
}

/// Resolves `path` to an absolute canonical path when it exists on disk, or an
/// absolute path joined with the current working directory otherwise.
pub fn canonicalize_or_abs(path: PathBuf) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| {
        if path.is_absolute() {
            path
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(path)
        }
    })
}

/// Bevy [`AssetReader`] that resolves relative asset paths against the current
/// [`CampaignAssetRoot`].
pub struct DynamicCampaignAssetReader {
    root: Arc<RwLock<PathBuf>>,
}

impl DynamicCampaignAssetReader {
    /// Returns the currently active campaign root directory.
    fn current_root(&self) -> PathBuf {
        match self.root.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }
}

impl AssetReader for DynamicCampaignAssetReader {
    async fn read<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        let full_path = self.current_root().join(path);
        let bytes = std::fs::read(&full_path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                AssetReaderError::NotFound(full_path)
            } else {
                e.into()
            }
        })?;
        Ok(VecReader::new(bytes))
    }

    async fn read_meta<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        let mut meta_os = path.as_os_str().to_os_string();
        meta_os.push(".meta");
        let full_path = self.current_root().join(PathBuf::from(meta_os));
        let bytes = std::fs::read(&full_path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                AssetReaderError::NotFound(full_path)
            } else {
                e.into()
            }
        })?;
        Ok(VecReader::new(bytes))
    }

    async fn read_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> Result<Box<PathStream>, AssetReaderError> {
        let reader = FileAssetReader::new(self.current_root());
        reader.read_directory(path).await
    }

    async fn is_directory<'a>(&'a self, path: &'a Path) -> Result<bool, AssetReaderError> {
        let full_path = self.current_root().join(path);
        let metadata = full_path
            .metadata()
            .map_err(|_| AssetReaderError::NotFound(full_path))?;
        Ok(metadata.file_type().is_dir())
    }
}

/// Bevy resource specifying the directory scanned for playable campaigns in the
/// New Game campaign selector.
///
/// Defaults to `"campaigns"` at runtime. Tests can override this resource to
/// point at `"data"` or a temporary fixture directory.
///
/// # Examples
///
/// ```
/// use antares::game::resources::CampaignsDirectory;
/// use std::path::PathBuf;
///
/// let dir = CampaignsDirectory::default();
/// assert_eq!(dir.0, PathBuf::from("campaigns"));
/// ```
#[derive(Resource, Clone, Debug, PartialEq, Eq)]
pub struct CampaignsDirectory(pub PathBuf);

impl Default for CampaignsDirectory {
    fn default() -> Self {
        Self(PathBuf::from("campaigns"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::io::AssetReader;

    #[test]
    fn test_campaign_asset_root_switches_reader_target() {
        let dir_a = tempfile::TempDir::new().unwrap();
        let dir_b = tempfile::TempDir::new().unwrap();

        std::fs::write(dir_a.path().join("hello.txt"), b"from_a").unwrap();
        std::fs::write(dir_b.path().join("hello.txt"), b"from_b").unwrap();

        let root = CampaignAssetRoot::new(dir_a.path().to_path_buf());
        let reader = root.reader();

        let bytes_a = bevy::tasks::block_on(async {
            let mut r = reader.read(Path::new("hello.txt")).await.unwrap();
            let mut buf = Vec::new();
            r.read_to_end(&mut buf).await.unwrap();
            buf
        });
        assert_eq!(bytes_a, b"from_a");

        root.set(dir_b.path().to_path_buf());

        let bytes_b = bevy::tasks::block_on(async {
            let mut r = reader.read(Path::new("hello.txt")).await.unwrap();
            let mut buf = Vec::new();
            r.read_to_end(&mut buf).await.unwrap();
            buf
        });
        assert_eq!(bytes_b, b"from_b");
    }
}
