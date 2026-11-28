use anyhow::{Context, Result};
use std::{fs, io::Write, path::Path};

/// Replaces `path` with `bytes` through a synced temporary file in the same
/// directory: for user data, which must survive a power loss.
///
/// # Errors
/// Fails when `path` has no parent, or the directory, the temporary file or the rename fails.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    replace(path, bytes, true)
}

/// Replaces `path` with `bytes` through a temporary file in the same directory,
/// without syncing: for program state (window sizes), where losing the latest
/// value on a power loss costs nothing.
///
/// # Errors
/// Fails when `path` has no parent, or the directory, the temporary file or the rename fails.
pub fn replace_state(path: &Path, bytes: &[u8]) -> Result<()> {
    replace(path, bytes, false)
}

fn replace(path: &Path, bytes: &[u8], sync: bool) -> Result<()> {
    let parent = path.parent().context("File has no parent directory")?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    fs::create_dir_all(parent)?;
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    staged.write_all(bytes)?;
    if sync {
        staged.as_file().sync_all()?;
    }
    staged
        .persist(path)
        .with_context(|| format!("Replace {}", path.display()))?;
    if sync {
        // The rename lives in the directory; without this a power loss can
        // bring the old file back.
        fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}
