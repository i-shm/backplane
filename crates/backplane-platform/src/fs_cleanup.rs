//! Safe host directory cleanup with Linux rootless Podman user-namespace fallback.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::error::PlatformError;

/// Safely removes `target` only after verifying its canonical path resides strictly beneath `root`.
///
/// First attempts [`std::fs::remove_dir_all`]. On Linux, if removal fails with
/// [`std::io::ErrorKind::PermissionDenied`] (common for files owned by mapped UIDs inside a
/// rootless Podman user namespace), falls back to invoking `podman unshare rm -rf -- <canonical>`
/// directly without a shell.
///
/// Returns `Ok(false)` when `target` does not exist, or `Ok(true)` when it was removed.
///
/// # Errors
/// Returns [`PlatformError::InvalidSpec`] when either path violates containment/symlink rules,
/// [`PlatformError::Io`] on filesystem errors, or [`PlatformError::Transport`] if the Linux
/// rootless `podman unshare` fallback exits non-zero.
pub fn remove_dir_all_under_root(root: &Path, target: &Path) -> Result<bool, PlatformError> {
    let Some(canonical_target) = validate_removable_dir(root, target)? else {
        return Ok(false);
    };

    match fs::remove_dir_all(&canonical_target) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
            remove_dir_permission_denied_fallback(&canonical_target, err)
        }
        Err(err) => Err(PlatformError::Io(err)),
    }
}

fn validate_removable_dir(root: &Path, target: &Path) -> Result<Option<PathBuf>, PlatformError> {
    if !root.is_absolute()
        || root
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(PlatformError::InvalidSpec {
            reason: format!(
                "cleanup root '{}' must be an absolute path without '..' components",
                root.display()
            ),
        });
    }

    if !target.is_absolute()
        || target
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(PlatformError::InvalidSpec {
            reason: format!(
                "cleanup target '{}' must be an absolute path without '..' components",
                target.display()
            ),
        });
    }

    let meta = match fs::symlink_metadata(target) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(PlatformError::Io(err)),
    };

    if meta.file_type().is_symlink() {
        return Err(PlatformError::InvalidSpec {
            reason: format!(
                "refusing to remove symlink cleanup target '{}'",
                target.display()
            ),
        });
    }

    if !meta.is_dir() {
        return Err(PlatformError::InvalidSpec {
            reason: format!("cleanup target '{}' is not a directory", target.display()),
        });
    }

    let canonical_root = match fs::canonicalize(root) {
        Ok(path) => path,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(PlatformError::InvalidSpec {
                reason: format!("cleanup root '{}' does not exist", root.display()),
            });
        }
        Err(err) => return Err(PlatformError::Io(err)),
    };

    let canonical_target = match fs::canonicalize(target) {
        Ok(path) => path,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(PlatformError::Io(err)),
    };

    if !canonical_target.starts_with(&canonical_root)
        || canonical_target == canonical_root
        || canonical_target == Path::new("/")
    {
        return Err(PlatformError::InvalidSpec {
            reason: format!(
                "canonical cleanup target '{}' escapes root '{}'",
                canonical_target.display(),
                canonical_root.display()
            ),
        });
    }

    Ok(Some(canonical_target))
}

#[cfg(target_os = "linux")]
fn remove_dir_permission_denied_fallback(
    canonical_target: &Path,
    original_err: io::Error,
) -> Result<bool, PlatformError> {
    use std::process::Command;

    tracing::info!(
        target = %canonical_target.display(),
        error = %original_err,
        "std::fs::remove_dir_all hit permission denied; retrying via `podman unshare rm -rf`"
    );

    let output = Command::new("podman")
        .args(["unshare", "rm", "-rf", "--"])
        .arg(canonical_target)
        .output()
        .map_err(|spawn_err| {
            PlatformError::Io(io::Error::new(
                original_err.kind(),
                format!(
                    "permission denied removing '{}': {original_err}; fallback `podman unshare rm -rf` failed to spawn: {spawn_err}",
                    canonical_target.display()
                ),
            ))
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(PlatformError::Transport {
            message: format!(
                "failed to remove '{}' via `podman unshare rm -rf` (status {}): {} (initial error: {original_err})",
                canonical_target.display(),
                output.status,
                stderr.trim()
            ),
        });
    }

    if canonical_target.exists() {
        return Err(PlatformError::Transport {
            message: format!(
                "`podman unshare rm -rf` exited successfully but '{}' still exists",
                canonical_target.display()
            ),
        });
    }

    Ok(true)
}

#[cfg(not(target_os = "linux"))]
fn remove_dir_permission_denied_fallback(
    _canonical_target: &Path,
    original_err: io::Error,
) -> Result<bool, PlatformError> {
    Err(PlatformError::Io(original_err))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_nested_directory_strictly_under_root_and_is_idempotent() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let root = temp.path().join("instances");
        let target = root.join("hermes-a");
        fs::create_dir_all(target.join("nested")).expect("create nested dir");
        fs::write(target.join("nested/data.txt"), b"hello").expect("write file");

        let removed = remove_dir_all_under_root(&root, &target).expect("remove under root");
        assert!(removed);
        assert!(!target.exists());

        let removed_again =
            remove_dir_all_under_root(&root, &target).expect("second removal is idempotent");
        assert!(!removed_again);
    }

    #[test]
    fn rejects_root_itself_outside_paths_parent_traversal_and_non_dirs() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let root = temp.path().join("instances");
        let outside = temp.path().join("outside");
        let file_inside = root.join("plain-file");
        fs::create_dir_all(&root).expect("create root");
        fs::create_dir_all(&outside).expect("create outside");
        fs::write(&file_inside, b"not-a-dir").expect("write file");

        assert!(matches!(
            remove_dir_all_under_root(&root, &root),
            Err(PlatformError::InvalidSpec { .. })
        ));
        assert!(matches!(
            remove_dir_all_under_root(&root, &outside),
            Err(PlatformError::InvalidSpec { .. })
        ));
        assert!(matches!(
            remove_dir_all_under_root(&root, &root.join("../outside")),
            Err(PlatformError::InvalidSpec { .. })
        ));
        assert!(matches!(
            remove_dir_all_under_root(&root, &file_inside),
            Err(PlatformError::InvalidSpec { .. })
        ));
        assert!(outside.is_dir(), "outside directory must remain intact");
        assert!(file_inside.is_file(), "plain file must remain intact");
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_target_without_touching_outside_directory() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().expect("create tempdir");
        let root = temp.path().join("instances");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&root).expect("create root");
        fs::create_dir_all(&outside).expect("create outside");
        fs::write(outside.join("keep.txt"), b"important").expect("write outside file");

        let link = root.join("hermes-link");
        symlink(&outside, &link).expect("create symlink");

        let err =
            remove_dir_all_under_root(&root, &link).expect_err("symlink target must be rejected");
        assert!(matches!(err, PlatformError::InvalidSpec { .. }));
        assert!(outside.join("keep.txt").is_file());
    }
}
