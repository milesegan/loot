use std::io;
use std::path::{Path, PathBuf};

use crate::fs_utils::{canonicalize_path, glob_pattern};
use crate::transcode::SOURCE_EXTENSIONS;

const PRUNE_EXTENSIONS: &[&str] = &["mp3", "opus", "m4a", "flac"];

fn has_source_counterpart(source_dirs: &[PathBuf], relative: &Path) -> bool {
    source_dirs.iter().any(|source_dir| {
        let source_path = source_dir.join(relative);
        SOURCE_EXTENSIONS
            .iter()
            .any(|extension| source_path.with_extension(extension).exists())
    })
}

/// Removes transcoded files from the destination when the source file no longer exists.
pub fn prune(source_dirs: &[PathBuf], dest_dir: &Path, dry_run: bool) -> io::Result<()> {
    let canonical = canonicalize_path(dest_dir)?;
    println!("processing {}", canonical.display());

    let pattern = glob_pattern(&canonical, PRUNE_EXTENSIONS);
    for entry in globwalk::glob(&pattern)
        .map_err(|err| io::Error::other(format!("glob error: {err}")))?
        .filter_map(Result::ok)
    {
        let Ok(relative) = entry.path().strip_prefix(&canonical) else {
            continue;
        };
        if has_source_counterpart(source_dirs, relative) {
            continue;
        }
        println!("{:?}", entry.path());
        if !dry_run {
            std::fs::remove_file(entry.path()).ok();
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use tempfile::tempdir;

    use super::has_source_counterpart;

    #[test]
    fn detects_existing_flac_in_any_source_dir() {
        let source_a = tempdir().expect("tempdir");
        let source_b = tempdir().expect("tempdir");
        let relative = Path::new("Artist/Album/track.mp3");
        let flac_path = source_b.path().join(relative).with_extension("flac");
        fs::create_dir_all(flac_path.parent().expect("parent")).expect("mkdirs");
        fs::write(&flac_path, b"audio").expect("write");

        let sources = vec![source_a.path().to_path_buf(), source_b.path().to_path_buf()];

        assert!(has_source_counterpart(&sources, relative));
    }

    #[test]
    fn detects_existing_m4a_source_counterpart() {
        let source = tempdir().expect("tempdir");
        let relative = Path::new("Artist/Album/track.mp3");
        let m4a_path = source.path().join(relative).with_extension("m4a");
        fs::create_dir_all(m4a_path.parent().expect("parent")).expect("mkdirs");
        fs::write(&m4a_path, b"audio").expect("write");

        let sources = vec![source.path().to_path_buf()];

        assert!(has_source_counterpart(&sources, relative));
    }

    #[test]
    fn returns_false_when_no_source_file_exists() {
        let source = tempdir().expect("tempdir");
        let sources = vec![source.path().to_path_buf()];

        assert!(!has_source_counterpart(
            &sources,
            Path::new("Artist/Album/missing.m4a")
        ));
    }
}
