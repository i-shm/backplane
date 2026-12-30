//! Safe ZIP archive creation and SHA-256 verification for instance export and archive jobs.

use std::fmt::Write as _;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use backplane_domain::{ArchiveArtifactResult, RemoveMode, validate_instance_name};
use chrono::{DateTime, Utc};
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Python 3 script executed inside a running container to archive `/opt/data` with full access
/// to container subuid-owned files (such as `.env`), skipping symlinks, special files, lock/tmp
/// files, and `state/*.heartbeat`.
///
/// Expects `sys.argv[1]` = source data directory and `sys.argv[2]` = destination temporary ZIP path.
pub const PYTHON_ARCHIVE_SCRIPT: &str = r#"import json, os, stat, sys, zipfile

src = os.path.abspath(sys.argv[1])
dst = os.path.abspath(sys.argv[2])
skipped = 0

def skip_file(rel):
    name = os.path.basename(rel)
    if name == "gateway.lock" or name.endswith(".lock") or name.endswith(".tmp"):
        return True
    parent = os.path.basename(os.path.dirname(rel))
    return parent == "state" and name.endswith(".heartbeat")

with zipfile.ZipFile(dst, "w", compression=zipfile.ZIP_DEFLATED) as zf:
    def walk(cur):
        global skipped
        try:
            names = sorted(os.listdir(cur))
        except PermissionError:
            skipped += 1
            return
        except FileNotFoundError:
            return
        for name in names:
            full = os.path.join(cur, name)
            if os.path.abspath(full) == dst:
                continue
            try:
                st = os.lstat(full)
            except FileNotFoundError:
                continue
            except PermissionError:
                skipped += 1
                continue
            mode = st.st_mode
            if stat.S_ISLNK(mode):
                continue
            rel = os.path.relpath(full, src).replace(os.sep, "/")
            if stat.S_ISDIR(mode):
                zf.writestr(rel + "/", b"")
                walk(full)
            elif stat.S_ISREG(mode):
                if skip_file(rel):
                    continue
                try:
                    zf.write(full, arcname=rel)
                except PermissionError:
                    skipped += 1
                except FileNotFoundError:
                    continue
    walk(src)

os.chmod(dst, 0o644)
print(json.dumps({"skipped_unreadable": skipped}))
"#;

/// Parses the JSON summary printed by [`PYTHON_ARCHIVE_SCRIPT`] and returns `skipped_unreadable`.
#[must_use]
pub fn parse_python_archive_skipped(stdout: &str) -> u64 {
    stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .and_then(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .and_then(|val| {
            val.get("skipped_unreadable")
                .and_then(serde_json::Value::as_u64)
        })
        .unwrap_or(0)
}

const SHA256_BUF_SIZE: usize = 64 * 1024;

#[rustfmt::skip]
const SHA256_INIT: [u32; 8] = [
    0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a,
    0x510e_527f, 0x9b05_688c, 0x1f83_d9ab, 0x5be0_cd19,
];

#[rustfmt::skip]
const SHA256_K: [u32; 64] = [
    0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5,
    0x3956_c25b, 0x59f1_11f1, 0x923f_82a4, 0xab1c_5ed5,
    0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3,
    0x72be_5d74, 0x80de_b1fe, 0x9bdc_06a7, 0xc19b_f174,
    0xe49b_69c1, 0xefbe_4786, 0x0fc1_9dc6, 0x240c_a1cc,
    0x2de9_2c6f, 0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da,
    0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7,
    0xc6e0_0bf3, 0xd5a7_9147, 0x06ca_6351, 0x1429_2967,
    0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc, 0x5338_0d13,
    0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85,
    0xa2bf_e8a1, 0xa81a_664b, 0xc24b_8b70, 0xc76c_51a3,
    0xd192_e819, 0xd699_0624, 0xf40e_3585, 0x106a_a070,
    0x19a4_c116, 0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5,
    0x391c_0cb3, 0x4ed8_aa4a, 0x5b9c_ca4f, 0x682e_6ff3,
    0x748f_82ee, 0x78a5_636f, 0x84c8_7814, 0x8cc7_0208,
    0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7, 0xc671_78f2,
];

/// Creates a compressed ZIP archive of `data_dir` inside `archive_root`, writing atomically via a
/// temporary file before renaming and computing the exact byte size and SHA-256 digest.
///
/// The archive walks `data_dir` without following symlinks and skips symlinks, special files
/// (sockets, FIFOs, devices), `*.lock`, `*.tmp`, `gateway.lock`, and `state/*.heartbeat`. All
/// other regular files and subdirectories are included with preserved relative paths.
///
/// Security note: exported archives include all regular files in `data_dir`, which may contain
/// instance secrets or credentials.
///
/// # Errors
/// Returns a descriptive error string when inputs are invalid, `data_dir` is missing, or ZIP/I/O
/// operations fail.
pub fn create_instance_archive(
    archive_root: &Path,
    data_dir: &Path,
    instance_name: &str,
    mode: RemoveMode,
) -> Result<ArchiveArtifactResult, String> {
    let uuid_simple = Uuid::new_v4().simple().to_string();
    let short_id = &uuid_simple[..8];
    create_instance_archive_at(
        archive_root,
        data_dir,
        instance_name,
        mode,
        Utc::now(),
        short_id,
    )
}

pub(crate) fn create_instance_archive_at(
    archive_root: &Path,
    data_dir: &Path,
    instance_name: &str,
    mode: RemoveMode,
    now: DateTime<Utc>,
    short_id: &str,
) -> Result<ArchiveArtifactResult, String> {
    validate_instance_name(instance_name).map_err(|err| err.to_string())?;

    if short_id.is_empty() || !short_id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(format!("invalid archive short_id '{short_id}'"));
    }

    if !archive_root.is_absolute()
        || archive_root
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(format!(
            "agent archive_root '{}' must be an absolute path without '..' components",
            archive_root.display()
        ));
    }

    let data_meta = fs::symlink_metadata(data_dir).map_err(|err| {
        if err.kind() == io::ErrorKind::NotFound {
            format!(
                "instance data directory '{}' does not exist",
                data_dir.display()
            )
        } else {
            format!(
                "failed to inspect instance data directory '{}': {err}",
                data_dir.display()
            )
        }
    })?;
    if data_meta.file_type().is_symlink() {
        return Err(format!(
            "instance data directory '{}' must not be a symlink",
            data_dir.display()
        ));
    }
    if !data_meta.is_dir() {
        return Err(format!(
            "instance data path '{}' is not a directory",
            data_dir.display()
        ));
    }

    fs::create_dir_all(archive_root).map_err(|err| {
        format!(
            "failed to create archive root '{}': {err}",
            archive_root.display()
        )
    })?;
    let canonical_archive_root = fs::canonicalize(archive_root).map_err(|err| {
        format!(
            "failed to canonicalize archive root '{}': {err}",
            archive_root.display()
        )
    })?;

    let timestamp = now.format("%Y%m%dT%H%M%SZ");
    let file_name = format!("{instance_name}-{timestamp}-{short_id}.zip");
    let final_path = canonical_archive_root.join(&file_name);
    let temp_path = canonical_archive_root.join(format!(".{file_name}.part"));

    let build_outcome = (|| -> Result<(u64, String, u64), String> {
        let skipped_unreadable = write_zip_from_dir(data_dir, &temp_path)?;
        let (size_bytes, sha256) = sha256_file(&temp_path).map_err(|err| {
            format!(
                "failed to hash temporary archive '{}': {err}",
                temp_path.display()
            )
        })?;
        Ok((size_bytes, sha256, skipped_unreadable))
    })();

    let (size_bytes, sha256, skipped_unreadable) = match build_outcome {
        Ok(res) => res,
        Err(err) => {
            let _ = fs::remove_file(&temp_path);
            return Err(err);
        }
    };

    if let Err(err) = fs::rename(&temp_path, &final_path) {
        let _ = fs::remove_file(&temp_path);
        return Err(format!(
            "failed to finalize archive '{}' from temporary file: {err}",
            final_path.display()
        ));
    }

    let canonical_final = fs::canonicalize(&final_path).map_err(|err| {
        format!(
            "failed to canonicalize finalized archive '{}': {err}",
            final_path.display()
        )
    })?;
    if !canonical_final.starts_with(&canonical_archive_root)
        || canonical_final == canonical_archive_root
    {
        return Err(format!(
            "finalized archive '{}' escapes configured archive root '{}'",
            canonical_final.display(),
            canonical_archive_root.display()
        ));
    }

    Ok(ArchiveArtifactResult {
        archive_path: canonical_final.display().to_string(),
        file_name,
        size_bytes,
        sha256,
        mode,
        partial: skipped_unreadable > 0,
        skipped_unreadable,
    })
}

/// Copies a prebuilt ZIP archive (for example produced inside a running container) into
/// `archive_root` atomically, verifies SHA-256 and archive-root containment, and returns
/// [`ArchiveArtifactResult`].
///
/// # Errors
/// Returns a descriptive error string when inputs are invalid, `staged_zip` is missing/empty/a
/// symlink, or atomic finalization fails.
pub fn finalize_prebuilt_archive(
    archive_root: &Path,
    staged_zip: &Path,
    instance_name: &str,
    mode: RemoveMode,
    skipped_unreadable: u64,
) -> Result<ArchiveArtifactResult, String> {
    let uuid_simple = Uuid::new_v4().simple().to_string();
    let short_id = &uuid_simple[..8];
    finalize_prebuilt_archive_at(
        archive_root,
        staged_zip,
        instance_name,
        mode,
        skipped_unreadable,
        Utc::now(),
        short_id,
    )
}

pub(crate) fn finalize_prebuilt_archive_at(
    archive_root: &Path,
    staged_zip: &Path,
    instance_name: &str,
    mode: RemoveMode,
    skipped_unreadable: u64,
    now: DateTime<Utc>,
    short_id: &str,
) -> Result<ArchiveArtifactResult, String> {
    validate_instance_name(instance_name).map_err(|err| err.to_string())?;

    if short_id.is_empty() || !short_id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(format!("invalid archive short_id '{short_id}'"));
    }

    if !archive_root.is_absolute()
        || archive_root
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(format!(
            "agent archive_root '{}' must be an absolute path without '..' components",
            archive_root.display()
        ));
    }

    let staged_meta = fs::symlink_metadata(staged_zip).map_err(|err| {
        format!(
            "failed to inspect staged archive '{}': {err}",
            staged_zip.display()
        )
    })?;
    if staged_meta.file_type().is_symlink() || !staged_meta.is_file() {
        return Err(format!(
            "staged archive '{}' must be a regular non-symlink file",
            staged_zip.display()
        ));
    }
    if staged_meta.len() == 0 {
        return Err(format!(
            "staged archive '{}' is empty",
            staged_zip.display()
        ));
    }

    fs::create_dir_all(archive_root).map_err(|err| {
        format!(
            "failed to create archive root '{}': {err}",
            archive_root.display()
        )
    })?;
    let canonical_archive_root = fs::canonicalize(archive_root).map_err(|err| {
        format!(
            "failed to canonicalize archive root '{}': {err}",
            archive_root.display()
        )
    })?;

    let timestamp = now.format("%Y%m%dT%H%M%SZ");
    let file_name = format!("{instance_name}-{timestamp}-{short_id}.zip");
    let final_path = canonical_archive_root.join(&file_name);
    let temp_path = canonical_archive_root.join(format!(".{file_name}.part"));

    let copy_outcome = (|| -> Result<(u64, String), String> {
        let mut src = fs::File::open(staged_zip).map_err(|err| {
            format!(
                "failed to open staged archive '{}': {err}",
                staged_zip.display()
            )
        })?;
        let mut dst = fs::File::create(&temp_path).map_err(|err| {
            format!(
                "failed to create temporary archive '{}': {err}",
                temp_path.display()
            )
        })?;
        io::copy(&mut src, &mut dst).map_err(|err| {
            format!(
                "failed to copy staged archive '{}' into archive root: {err}",
                staged_zip.display()
            )
        })?;
        dst.sync_all().map_err(|err| {
            format!(
                "failed to sync temporary archive '{}': {err}",
                temp_path.display()
            )
        })?;
        drop(dst);
        sha256_file(&temp_path).map_err(|err| {
            format!(
                "failed to hash temporary archive '{}': {err}",
                temp_path.display()
            )
        })
    })();

    let (size_bytes, sha256) = match copy_outcome {
        Ok(res) => res,
        Err(err) => {
            let _ = fs::remove_file(&temp_path);
            return Err(err);
        }
    };

    if let Err(err) = fs::rename(&temp_path, &final_path) {
        let _ = fs::remove_file(&temp_path);
        return Err(format!(
            "failed to finalize archive '{}' from temporary file: {err}",
            final_path.display()
        ));
    }

    let canonical_final = fs::canonicalize(&final_path).map_err(|err| {
        format!(
            "failed to canonicalize finalized archive '{}': {err}",
            final_path.display()
        )
    })?;
    if !canonical_final.starts_with(&canonical_archive_root)
        || canonical_final == canonical_archive_root
    {
        return Err(format!(
            "finalized archive '{}' escapes configured archive root '{}'",
            canonical_final.display(),
            canonical_archive_root.display()
        ));
    }

    Ok(ArchiveArtifactResult {
        archive_path: canonical_final.display().to_string(),
        file_name,
        size_bytes,
        sha256,
        mode,
        partial: skipped_unreadable > 0,
        skipped_unreadable,
    })
}

fn write_zip_from_dir(data_dir: &Path, zip_path: &Path) -> Result<u64, String> {
    let file = fs::File::create(zip_path).map_err(|err| {
        format!(
            "failed to create temporary archive '{}': {err}",
            zip_path.display()
        )
    })?;
    let mut zip = ZipWriter::new(file);
    let mut skipped_unreadable: u64 = 0;

    walk_and_add_dir(data_dir, data_dir, &mut zip, &mut skipped_unreadable)?;

    let finished_file = zip.finish().map_err(|err| {
        format!(
            "failed to finalize ZIP archive '{}': {err}",
            zip_path.display()
        )
    })?;
    finished_file.sync_all().map_err(|err| {
        format!(
            "failed to sync finalized ZIP archive '{}': {err}",
            zip_path.display()
        )
    })?;

    Ok(skipped_unreadable)
}

fn walk_and_add_dir(
    root: &Path,
    current: &Path,
    zip: &mut ZipWriter<fs::File>,
    skipped_unreadable: &mut u64,
) -> Result<(), String> {
    let read_dir = match fs::read_dir(current) {
        Ok(entries) => entries,
        // Skip directories whose mapped subuid owner makes them unreadable to the host agent,
        // recording the skipped count so callers know the archive is partial.
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
            *skipped_unreadable = skipped_unreadable.saturating_add(1);
            return Ok(());
        }
        Err(err) => {
            return Err(format!(
                "failed to read directory '{}' during archive walk: {err}",
                current.display()
            ));
        }
    };

    let mut entries: Vec<PathBuf> = Vec::new();
    for entry in read_dir {
        let entry = entry.map_err(|err| {
            format!(
                "failed to inspect entry under '{}': {err}",
                current.display()
            )
        })?;
        entries.push(entry.path());
    }
    entries.sort();

    let dir_options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let file_options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    for entry_path in entries {
        let meta = match fs::symlink_metadata(&entry_path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
                *skipped_unreadable = skipped_unreadable.saturating_add(1);
                continue;
            }
            Err(err) => {
                return Err(format!(
                    "failed to stat '{}' during archive walk: {err}",
                    entry_path.display()
                ));
            }
        };
        let file_type = meta.file_type();
        let rel_path = entry_path.strip_prefix(root).map_err(|err| {
            format!(
                "failed to compute relative path for '{}': {err}",
                entry_path.display()
            )
        })?;

        if should_skip_archive_entry(rel_path, &file_type) {
            continue;
        }

        let rel_unix = relative_zip_path(rel_path)?;

        if file_type.is_dir() {
            zip.add_directory(format!("{rel_unix}/"), dir_options)
                .map_err(|err| {
                    format!("failed to add directory '{rel_unix}/' to archive: {err}")
                })?;
            walk_and_add_dir(root, &entry_path, zip, skipped_unreadable)?;
        } else if file_type.is_file() {
            let mut src = match fs::File::open(&entry_path) {
                Ok(file) => file,
                // Rootless container files can be owned by mapped subuid UIDs and unreadable by
                // the host agent user; skip them and mark the archive as partial.
                Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
                    *skipped_unreadable = skipped_unreadable.saturating_add(1);
                    continue;
                }
                Err(err) => {
                    return Err(format!(
                        "failed to open '{}' for archiving: {err}",
                        entry_path.display()
                    ));
                }
            };
            zip.start_file(&rel_unix, file_options)
                .map_err(|err| format!("failed to start file '{rel_unix}' in archive: {err}"))?;
            io::copy(&mut src, zip).map_err(|err| {
                format!(
                    "failed to write '{}' into archive: {err}",
                    entry_path.display()
                )
            })?;
        }
    }

    Ok(())
}

/// Returns `true` when an entry encountered during archive walk should be excluded.
///
/// Skips symlinks, non-regular/non-directory special files (such as Unix sockets and FIFOs),
/// `*.lock`, `*.tmp`, `gateway.lock`, and `state/*.heartbeat`.
pub(crate) fn should_skip_archive_entry(rel_path: &Path, file_type: &fs::FileType) -> bool {
    if file_type.is_symlink() {
        return true;
    }

    if !file_type.is_file() && !file_type.is_dir() {
        return true;
    }

    if !file_type.is_file() {
        return false;
    }

    let Some(name) = rel_path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };

    if name == "gateway.lock" || name.ends_with(".lock") || name.ends_with(".tmp") {
        return true;
    }

    name.ends_with(".heartbeat")
        && rel_path
            .parent()
            .and_then(|parent| parent.file_name())
            .and_then(|dir| dir.to_str())
            == Some("state")
}

fn relative_zip_path(rel_path: &Path) -> Result<String, String> {
    let mut parts = Vec::new();
    for component in rel_path.components() {
        match component {
            Component::Normal(segment) => {
                let text = segment.to_str().ok_or_else(|| {
                    format!(
                        "non-UTF-8 path '{}' cannot be archived safely",
                        rel_path.display()
                    )
                })?;
                parts.push(text);
            }
            Component::CurDir => {}
            _ => {
                return Err(format!(
                    "unexpected path component in relative archive path '{}'",
                    rel_path.display()
                ));
            }
        }
    }
    if parts.is_empty() {
        return Err("empty relative path encountered during archive walk".to_owned());
    }
    Ok(parts.join("/"))
}

/// Computes exact byte size and lowercase hexadecimal FIPS 180-4 SHA-256 digest of a file via
/// streaming reads without loading the entire file into memory.
pub(crate) fn sha256_file(path: &Path) -> Result<(u64, String), io::Error> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; SHA256_BUF_SIZE];
    let mut total_bytes: u64 = 0;

    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
        total_bytes = total_bytes.saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
    }

    let digest = hasher.finalize();
    Ok((total_bytes, format_hex_lower(&digest)))
}

struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Sha256 {
    const fn new() -> Self {
        Self {
            state: SHA256_INIT,
            buf: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    fn update(&mut self, mut input: &[u8]) {
        self.total_len = self
            .total_len
            .wrapping_add(u64::try_from(input.len()).unwrap_or(u64::MAX));

        if self.buf_len > 0 {
            let need = 64 - self.buf_len;
            let take = input.len().min(need);
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&input[..take]);
            self.buf_len += take;
            input = &input[take..];

            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }

        while input.len() >= 64 {
            let (chunk, rest) = input.split_at(64);
            let mut block = [0u8; 64];
            block.copy_from_slice(chunk);
            self.compress(&block);
            input = rest;
        }

        if !input.is_empty() {
            self.buf[..input.len()].copy_from_slice(input);
            self.buf_len = input.len();
        }
    }

    fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total_len.wrapping_mul(8);

        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;

        if self.buf_len > 56 {
            self.buf[self.buf_len..64].fill(0);
            let block = self.buf;
            self.compress(&block);
            self.buf_len = 0;
        }

        self.buf[self.buf_len..56].fill(0);
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        self.compress(&block);

        let mut digest = [0u8; 32];
        for (slot, word) in digest.chunks_exact_mut(4).zip(self.state) {
            slot.copy_from_slice(&word.to_be_bytes());
        }
        digest
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (slot, chunk) in w[..16].iter_mut().zip(block.chunks_exact(4)) {
            *slot = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;

        for (&k, &word) in SHA256_K.iter().zip(w.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k)
                .wrapping_add(word);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }
}

fn format_hex_lower(digest: &[u8; 32]) -> String {
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use chrono::TimeZone;
    use zip::ZipArchive;

    use super::*;

    #[test]
    fn streaming_sha256_matches_nist_vectors_across_chunk_boundaries() {
        let mut h_empty = Sha256::new();
        h_empty.update(b"");
        assert_eq!(
            format_hex_lower(&h_empty.finalize()),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        let mut h_abc = Sha256::new();
        h_abc.update(b"a");
        h_abc.update(b"bc");
        assert_eq!(
            format_hex_lower(&h_abc.finalize()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let two_block = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        let mut h_two = Sha256::new();
        for chunk in two_block.chunks(7) {
            h_two.update(chunk);
        }
        assert_eq!(
            format_hex_lower(&h_two.finalize()),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn creates_zip_with_expected_entries_skips_excluded_files_and_verifies_hash() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let data_dir = temp.path().join("instances/hermes-alpha");
        let archive_root = temp.path().join("archives");

        fs::create_dir_all(data_dir.join("config")).expect("create config dir");
        fs::create_dir_all(data_dir.join("state")).expect("create state dir");
        fs::create_dir_all(data_dir.join("empty-dir")).expect("create empty dir");

        fs::write(data_dir.join("config/hermes.toml"), b"port = 9120\n").expect("write config");
        fs::write(data_dir.join("secrets.env"), b"API_KEY=secret\n").expect("write secrets");
        fs::write(data_dir.join("state/session.json"), b"{\"ok\":true}").expect("write session");

        // Excluded files:
        fs::write(data_dir.join("gateway.lock"), b"pid=1").expect("write gateway.lock");
        fs::write(data_dir.join("custom.lock"), b"locked").expect("write custom.lock");
        fs::write(data_dir.join("cache.tmp"), b"temp").expect("write tmp");
        fs::write(data_dir.join("state/worker.heartbeat"), b"alive").expect("write heartbeat");

        let outside = temp.path().join("outside-secret.txt");
        fs::write(&outside, b"must-not-be-archived").expect("write outside");

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            use std::os::unix::net::UnixListener;

            symlink(&outside, data_dir.join("escape-link.txt")).expect("create file symlink");
            symlink(&data_dir, data_dir.join("loop-dir-link")).expect("create dir symlink");
            let _sock = UnixListener::bind(data_dir.join("ipc.sock")).expect("bind unix socket");
        }

        let fixed_time = Utc
            .with_ymd_and_hms(2026, 12, 29, 12, 34, 56)
            .single()
            .expect("valid timestamp");

        let artifact = create_instance_archive_at(
            &archive_root,
            &data_dir,
            "hermes-alpha",
            RemoveMode::Export,
            fixed_time,
            "deadbeef",
        )
        .expect("create archive");

        assert_eq!(
            artifact.file_name,
            "hermes-alpha-20261229T123456Z-deadbeef.zip"
        );
        assert_eq!(artifact.mode, RemoveMode::Export);
        assert!(!artifact.partial);
        assert_eq!(artifact.skipped_unreadable, 0);

        let zip_path = PathBuf::from(&artifact.archive_path);
        assert!(zip_path.is_file());
        let (actual_size, actual_sha256) = sha256_file(&zip_path).expect("rehash zip");
        assert_eq!(artifact.size_bytes, actual_size);
        assert_eq!(artifact.sha256, actual_sha256);

        // No leftover temp .part file in archive root.
        let part_files: Vec<_> = fs::read_dir(&archive_root)
            .expect("read archive root")
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
            .collect();
        assert!(part_files.is_empty(), "temp .part file must be cleaned up");

        let zip_file = fs::File::open(&zip_path).expect("open zip");
        let mut archive = ZipArchive::new(zip_file).expect("parse zip");
        let mut files = BTreeMap::new();
        let mut dirs = Vec::new();
        for idx in 0..archive.len() {
            let mut entry = archive.by_index(idx).expect("read zip entry");
            let name = entry.name().to_owned();
            if entry.is_dir() {
                dirs.push(name);
            } else {
                let mut content = String::new();
                entry.read_to_string(&mut content).expect("read entry text");
                files.insert(name, content);
            }
        }

        assert!(dirs.contains(&"config/".to_owned()));
        assert!(dirs.contains(&"state/".to_owned()));
        assert!(dirs.contains(&"empty-dir/".to_owned()));
        assert_eq!(
            files.get("config/hermes.toml").map(String::as_str),
            Some("port = 9120\n")
        );
        assert_eq!(
            files.get("secrets.env").map(String::as_str),
            Some("API_KEY=secret\n")
        );
        assert_eq!(
            files.get("state/session.json").map(String::as_str),
            Some("{\"ok\":true}")
        );

        for excluded in [
            "gateway.lock",
            "custom.lock",
            "cache.tmp",
            "state/worker.heartbeat",
            "escape-link.txt",
            "loop-dir-link",
            "ipc.sock",
        ] {
            assert!(
                !files.contains_key(excluded),
                "excluded entry {excluded} must not appear in archive"
            );
        }
    }

    #[test]
    fn rejects_missing_data_dir_with_clear_error() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let missing = temp.path().join("instances/missing-inst");
        let archive_root = temp.path().join("archives");

        let err =
            create_instance_archive(&archive_root, &missing, "missing-inst", RemoveMode::Archive)
                .expect_err("missing data dir must fail");
        assert!(err.contains("does not exist"), "unexpected error: {err}");
    }

    #[test]
    fn parses_python_archive_summary_and_finalizes_prebuilt_archive() {
        assert_eq!(
            parse_python_archive_skipped(r#"{"skipped_unreadable": 3}"#),
            3
        );
        assert_eq!(
            parse_python_archive_skipped("warn\n{\"skipped_unreadable\":0}\n"),
            0
        );
        assert_eq!(parse_python_archive_skipped("not json"), 0);

        let temp = tempfile::tempdir().expect("create tempdir");
        let archive_root = temp.path().join("archives");
        let staged = temp.path().join("staged.zip.tmp");
        let sample_bytes =
            b"PK\x05\x06\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00";
        fs::write(&staged, sample_bytes).expect("write staged zip");

        let artifact = finalize_prebuilt_archive(
            &archive_root,
            &staged,
            "hermes-staged",
            RemoveMode::Export,
            2,
        )
        .expect("finalize prebuilt archive");
        assert!(artifact.partial);
        assert_eq!(artifact.skipped_unreadable, 2);
        assert_eq!(artifact.size_bytes, sample_bytes.len() as u64);
        assert!(PathBuf::from(&artifact.archive_path).is_file());
    }

    #[cfg(unix)]
    #[test]
    fn host_archive_marks_partial_when_file_is_unreadable() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().expect("create tempdir");
        let data_dir = temp.path().join("instances/hermes-partial");
        let archive_root = temp.path().join("archives");
        fs::create_dir_all(&data_dir).expect("create data dir");
        fs::write(data_dir.join("ok.txt"), b"readable").expect("write ok file");
        let secret_env = data_dir.join(".env");
        fs::write(&secret_env, b"SECRET=1\n").expect("write env");
        fs::set_permissions(&secret_env, fs::Permissions::from_mode(0o000)).expect("chmod 000");

        let is_unreadable = fs::File::open(&secret_env).is_err();
        let artifact = create_instance_archive(
            &archive_root,
            &data_dir,
            "hermes-partial",
            RemoveMode::Export,
        )
        .expect("host archive succeeds even with unreadable file");

        // Restore permissions so TempDir cleanup always succeeds.
        let _ = fs::set_permissions(&secret_env, fs::Permissions::from_mode(0o600));

        if is_unreadable {
            assert!(
                artifact.partial,
                "archive must be marked partial when files skipped"
            );
            assert_eq!(artifact.skipped_unreadable, 1);
        }
    }
}
