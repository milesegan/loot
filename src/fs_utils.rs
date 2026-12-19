use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::Result;

/// Canonicalizes a user-provided path, returning a descriptive I/O error on failure.
pub fn canonicalize_path(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    let path = path.as_ref();
    path.canonicalize().map_err(|err| {
        io::Error::new(
            err.kind(),
            format!("invalid path {}: {err}", path.display()),
        )
    })
}

/// Builds a recursive `globwalk` pattern rooted at `base` for the given extensions.
pub fn glob_pattern(base: &Path, extensions: &[&str]) -> String {
    format!(
        "{}/**/*.{{{}}}",
        base.to_string_lossy(),
        extensions.join(",")
    )
}

/// Returns a sibling temporary file path unique to the current process.
pub fn temp_sibling_path(dest: &Path, extension: &str) -> PathBuf {
    let file_name = dest
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    dest.with_file_name(format!(
        ".{file_name}.{}.tmp.{extension}",
        std::process::id()
    ))
}

/// Atomically writes `contents` to `dest` via a sibling temporary file and rename.
pub fn write_atomic(dest: &Path, contents: impl AsRef<[u8]>) -> io::Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = temp_sibling_path(dest, "part");
    if let Err(err) = fs::write(&tmp, contents) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, dest) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

/// Returns a displayable relative path string for `path` within `base`.
pub fn relative_path_string(base: &Path, path: &Path) -> Result<String> {
    Ok(path.strip_prefix(base)?.to_string_lossy().into_owned())
}

/// Returns the modified time for a file if its metadata can be read.
pub fn modified_time(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

/// Converts a system time into seconds since the Unix epoch.
pub fn unix_timestamp_secs(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use tempfile::tempdir;

    use super::{glob_pattern, modified_time, relative_path_string, unix_timestamp_secs};

    #[test]
    fn creates_glob_patterns_for_multiple_extensions() {
        let pattern = glob_pattern(Path::new("/tmp/music"), &["flac", "mp3"]);
        assert_eq!(pattern, "/tmp/music/**/*.{flac,mp3}");
    }

    #[test]
    fn returns_relative_path_strings() {
        let base = Path::new("/tmp/library");
        let child = base.join("Artist/Album/track.flac");

        let relative = relative_path_string(base, &child).expect("expected relative path");

        assert_eq!(relative, "Artist/Album/track.flac");
    }

    #[test]
    fn reads_file_modified_times() {
        let dir = tempdir().expect("expected temp dir");
        let file = dir.path().join("track.flac");
        fs::write(&file, b"audio").expect("expected temp file write to succeed");

        let modified = modified_time(&file);

        assert!(modified.is_some());
        assert!(unix_timestamp_secs(modified.expect("mtime")) > 0);
    }
}
