//! No-overwrite filesystem writer for offline bundles.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

use super::{ASSETS_DIR_NAME, BundleError, ENTRY_FILE_NAME, OfflineBundle, WrittenBundle};

fn is_safe_leaf_byte(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'.')
}

fn is_safe_generated_leaf(name: &str) -> bool {
    if name.is_empty() || name.starts_with('.') || name.len() > 64 {
        return false;
    }
    name.bytes().all(is_safe_leaf_byte)
}

fn validate_target_path(bundle_dir: &Path) -> Result<PathBuf, BundleError> {
    if bundle_dir.as_os_str().is_empty() {
        return Err(BundleError::InvalidDestination("empty bundle directory"));
    }
    let Some(leaf) = bundle_dir.file_name() else {
        let msg = "bundle path must name a new leaf directory";
        return Err(BundleError::InvalidDestination(msg));
    };
    if leaf.is_empty() {
        let msg = "bundle path must name a new leaf directory";
        return Err(BundleError::InvalidDestination(msg));
    }
    for comp in bundle_dir.components() {
        if matches!(comp, Component::ParentDir) {
            let msg = "parent directory traversal is not allowed";
            return Err(BundleError::InvalidDestination(msg));
        }
    }

    let parent = match bundle_dir.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let parent_meta = fs::symlink_metadata(parent).map_err(|err| match err.kind() {
        io::ErrorKind::NotFound => {
            BundleError::InvalidDestination("parent directory does not exist")
        }
        _ => BundleError::Io(err),
    })?;
    if parent_meta.file_type().is_symlink() || !parent_meta.is_dir() {
        let msg = "parent path must be an existing real directory";
        return Err(BundleError::InvalidDestination(msg));
    }

    match fs::symlink_metadata(bundle_dir) {
        Ok(_) => return Err(BundleError::DestinationExists(bundle_dir.to_path_buf())),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(BundleError::Io(err)),
    }

    let canonical_parent = parent.canonicalize().map_err(BundleError::Io)?;
    Ok(canonical_parent.join(leaf))
}

fn write_exclusive_file(path: &Path, bytes: &[u8]) -> Result<(), BundleError> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    let mut file = opts.open(path).map_err(|err| match err.kind() {
        io::ErrorKind::AlreadyExists => BundleError::DestinationExists(path.to_path_buf()),
        _ => BundleError::Io(err),
    })?;
    file.write_all(bytes).map_err(BundleError::Io)?;
    file.sync_all().map_err(BundleError::Io)
}

fn create_exclusive_dir(path: &Path) -> Result<(), BundleError> {
    fs::create_dir(path).map_err(|err| match err.kind() {
        io::ErrorKind::AlreadyExists => BundleError::DestinationExists(path.to_path_buf()),
        _ => BundleError::Io(err),
    })
}

pub(crate) fn write_bundle_to_dir(
    bundle: &OfflineBundle,
    bundle_dir: &Path,
) -> Result<WrittenBundle, BundleError> {
    for asset in &bundle.assets {
        if !is_safe_generated_leaf(&asset.file_name) {
            let msg = "asset file name failed safety check";
            return Err(BundleError::InvalidDestination(msg));
        }
    }

    let target_dir = validate_target_path(bundle_dir)?;
    create_exclusive_dir(&target_dir)?;

    let assets_dir = target_dir.join(ASSETS_DIR_NAME);
    create_exclusive_dir(&assets_dir)?;

    let entry_html = target_dir.join(ENTRY_FILE_NAME);
    write_exclusive_file(&entry_html, bundle.html.as_bytes())?;

    let mut asset_files = Vec::with_capacity(bundle.assets.len());
    for asset in &bundle.assets {
        let asset_path = assets_dir.join(&asset.file_name);
        write_exclusive_file(&asset_path, &asset.bytes)?;
        asset_files.push(asset_path);
    }

    Ok(WrittenBundle {
        bundle_dir: target_dir,
        entry_html,
        assets_dir,
        asset_files,
    })
}
