use colored::*;
use indicatif::{ProgressBar, ProgressStyle};
use lofty::prelude::*;
use lofty::read_from_path;
use lofty::tag::{Accessor, ItemKey};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use crate::fs_utils::{
    canonicalize_path, glob_pattern, relative_path_string, unix_timestamp_secs, write_atomic,
};

const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "flac", "wav", "m4a", "aac", "ogg", "opus", "wv", "ape",
];

const INDEX_VERSION: u32 = 1;

#[derive(Debug, Default, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Track {
    #[serde(default)]
    compilation: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    mtime: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bitrate: Option<u32>,
    // Kept as Option<String> to preserve empty-string values when tagged vs. omitting when untagged.
    #[serde(skip_serializing_if = "Option::is_none")]
    album: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    album_artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    composer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    genre: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    year: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    track_number: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    track_number_total: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    disk_number: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    disk_number_total: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    performer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    work: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    grouping: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<String>,
}

#[derive(Debug, Serialize)]
struct IndexFile<'a> {
    version: u32,
    tracks: &'a BTreeMap<String, Track>,
}

#[derive(Debug, Deserialize)]
struct RawIndexFile {
    tracks: BTreeMap<String, Value>,
}

/// Scans a music directory and writes or previews an `index.json` metadata file.
pub fn index_directory(dir_path: &Path, dry_run: bool, force: bool) -> io::Result<()> {
    if !dir_path.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("directory does not exist: {}", dir_path.display()),
        ));
    }

    if !dir_path.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("path is not a directory: {}", dir_path.display()),
        ));
    }

    let dir_path = canonicalize_path(dir_path)?;
    let dir_path = dir_path.as_path();

    println!(
        "{} {}",
        "🎵".bright_blue(),
        format!("Scanning directory: {}", dir_path.display())
            .bright_white()
            .bold()
    );

    let index_path = dir_path.join("index.json");
    let mut existing_tracks = load_existing_index(&index_path);
    println!(
        "{} Loaded existing index with {} tracks",
        "📚".bright_green(),
        existing_tracks.len().to_string().bright_yellow().bold()
    );

    let discovery_pb = ProgressBar::new_spinner();
    discovery_pb.set_style(
        ProgressStyle::default_spinner()
            .template("{spinner:.cyan} {msg}")
            .expect("valid spinner template"),
    );
    discovery_pb.set_message("🔍 Discovering audio files...");
    discovery_pb.enable_steady_tick(Duration::from_millis(80));

    let pattern = glob_pattern(dir_path, AUDIO_EXTENSIONS);
    let discovered: Vec<(String, PathBuf)> = globwalk::glob(&pattern)
        .map_err(|err| io::Error::other(format!("glob error: {err}")))?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let file_path = entry.path();
            let relative_path = relative_path_string(dir_path, file_path).ok()?;
            Some((relative_path, file_path.to_path_buf()))
        })
        .collect();

    let current_files: BTreeMap<String, (PathBuf, SystemTime)> = discovered
        .into_par_iter()
        .filter_map(|(relative_path, file_path)| {
            let modified = fs::metadata(&file_path).ok()?.modified().ok()?;
            Some((relative_path, (file_path, modified)))
        })
        .collect();

    discovery_pb.finish_with_message(format!(
        "{} Found {} audio files",
        "✓".bright_green().bold(),
        current_files.len().to_string().bright_yellow().bold()
    ));

    if current_files.is_empty() {
        println!(
            "{} No audio files found in directory tree",
            "⚠️".bright_yellow()
        );
        if !existing_tracks.is_empty() {
            println!(
                "{} Clearing existing index since no audio files found",
                "🧹".bright_blue()
            );
            existing_tracks.clear();
        }
    } else {
        let (files_to_process, files_to_remove) = if force {
            println!(
                "{} Force mode: regenerating entire index",
                "⚡".bright_yellow().bold()
            );
            existing_tracks.clear();
            (current_files, HashSet::new())
        } else {
            identify_changes(&existing_tracks, &current_files)
        };

        println!(
            "{} Files to process: {}",
            "⚡".bright_blue(),
            files_to_process.len().to_string().bright_yellow().bold()
        );
        println!(
            "{} Files to remove: {}",
            "🗑️".bright_red(),
            files_to_remove.len().to_string().bright_yellow().bold()
        );

        for file_to_remove in &files_to_remove {
            existing_tracks.remove(file_to_remove);
            println!("{} Removed: {}", "🗑️".red(), file_to_remove.dimmed());
        }

        if !files_to_process.is_empty() {
            let total = files_to_process.len();
            let pb = ProgressBar::new(total as u64);
            pb.set_style(
                ProgressStyle::default_bar()
                    .template(
                        "{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} {msg}",
                    )
                    .expect("valid progress bar template")
                    .progress_chars("█▉▊▋▌▍▎▏  "),
            );
            pb.set_message("🎵 Processing audio files...");

            let processed_count = AtomicUsize::new(0);
            let new_tracks: BTreeMap<String, Track> = files_to_process
                .par_iter()
                .filter_map(|(relative_path, (file_path, _))| {
                    let result = extract_metadata(file_path);
                    let count = processed_count.fetch_add(1, Ordering::Relaxed) + 1;
                    let file_name = relative_path.rsplit('/').next().unwrap_or(relative_path);

                    match result {
                        Ok(metadata) => {
                            if count.is_multiple_of(10) || count == total {
                                pb.set_message(format!("✓ {}", file_name.bright_green()));
                                pb.set_position(count as u64);
                            }
                            Some((relative_path.clone(), metadata))
                        }
                        Err(e) => {
                            pb.set_message(format!(
                                "✗ {} - {}",
                                file_name.bright_red(),
                                e.to_string().red()
                            ));
                            pb.set_position(count as u64);
                            None
                        }
                    }
                })
                .collect();

            pb.finish_with_message(format!(
                "{} Processed {} files successfully",
                "🎉".bright_green(),
                new_tracks.len().to_string().bright_yellow().bold()
            ));

            existing_tracks.extend(new_tracks);
        }
    }

    let index = IndexFile {
        version: INDEX_VERSION,
        tracks: &existing_tracks,
    };

    if dry_run {
        println!(
            "{} {} Would write index to: {}",
            "🔍".bright_blue(),
            "DRY RUN:".bright_yellow().bold(),
            index_path.display().to_string().bright_white()
        );
        println!(
            "{} Index would contain {} tracks",
            "📊".bright_blue(),
            existing_tracks.len().to_string().bright_yellow().bold()
        );
    } else {
        let json_string = serde_json::to_string_pretty(&index)
            .map_err(|err| io::Error::other(format!("serializing index JSON: {err}")))?;
        write_atomic(&index_path, json_string)?;
        println!(
            "{} Index written to: {} ({} tracks)",
            "💾".bright_green(),
            index_path.display().to_string().bright_white(),
            existing_tracks.len().to_string().bright_yellow().bold()
        );
    }

    Ok(())
}

fn load_existing_index(index_path: &Path) -> BTreeMap<String, Track> {
    if !index_path.exists() {
        return BTreeMap::new();
    }

    let content = match fs::read_to_string(index_path) {
        Ok(content) => content,
        Err(e) => {
            eprintln!("{} Error reading existing index: {}", "✗".red().bold(), e);
            return BTreeMap::new();
        }
    };

    let raw: RawIndexFile = match serde_json::from_str(&content) {
        Ok(raw) => raw,
        Err(e) => {
            eprintln!("{} Error parsing existing index: {}", "✗".red().bold(), e);
            return BTreeMap::new();
        }
    };

    raw.tracks
        .into_iter()
        .filter_map(|(path, value)| {
            let track: Track = serde_json::from_value(value).ok()?;
            Some((path, track))
        })
        .collect()
}

fn identify_changes(
    existing_tracks: &BTreeMap<String, Track>,
    current_files: &BTreeMap<String, (PathBuf, SystemTime)>,
) -> (BTreeMap<String, (PathBuf, SystemTime)>, HashSet<String>) {
    let files_to_remove = existing_tracks
        .keys()
        .filter(|path| !current_files.contains_key(*path))
        .cloned()
        .collect();

    let files_to_process = current_files
        .iter()
        .filter(
            |(path, (_, current_mtime))| match existing_tracks.get(*path) {
                Some(existing) => match existing.mtime {
                    Some(stored_timestamp) => {
                        unix_timestamp_secs(*current_mtime) != stored_timestamp
                    }
                    None => true,
                },
                None => true,
            },
        )
        .map(|(path, (file_path, mtime))| (path.clone(), (file_path.clone(), *mtime)))
        .collect();

    (files_to_process, files_to_remove)
}

fn extract_metadata(file_path: &Path) -> Result<Track, Box<dyn std::error::Error>> {
    let tagged_file = read_from_path(file_path)?;
    let properties = tagged_file.properties();

    let mut track = Track::default();

    if let Ok(file_metadata) = fs::metadata(file_path) {
        if let Ok(modified) = file_metadata.modified() {
            track.mtime = Some(unix_timestamp_secs(modified));
        }
        track.size = Some(file_metadata.len());
    }

    let duration_secs = properties.duration().as_secs();
    if duration_secs > 0 {
        track.duration = Some(duration_secs);
    }
    track.bitrate = properties.overall_bitrate();

    if let Some(tag) = tagged_file.primary_tag() {
        if let Some(compilation_flag) = tag.get_string(ItemKey::FlagCompilation) {
            let normalized = compilation_flag.trim();
            track.compilation = normalized == "1"
                || normalized.eq_ignore_ascii_case("true")
                || normalized.eq_ignore_ascii_case("yes");
        }

        track.album = Some(tag.album().map(|s| s.to_string()).unwrap_or_default());
        track.artist = Some(tag.artist().map(|s| s.to_string()).unwrap_or_default());
        track.title = tag.title().map(|s| s.to_string());
        track.album_artist = tag.get_string(ItemKey::AlbumArtist).map(str::to_owned);
        track.composer = tag.get_string(ItemKey::Composer).map(str::to_owned);
        track.genre = tag.genre().map(|s| s.to_string());
        track.year = tag.date().map(|d| d.year);
        track.track_number = tag.track();
        track.track_number_total = tag.track_total();
        track.disk_number = tag.disk();
        track.disk_number_total = tag.disk_total();
        track.performer = tag.get_string(ItemKey::Performer).map(str::to_owned);
        track.work = tag.get_string(ItemKey::Work).map(str::to_owned);
        track.grouping = tag.get_string(ItemKey::ContentGroup).map(str::to_owned);
        track.label = tag.get_string(ItemKey::Label).map(str::to_owned);
    }

    Ok(track)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime};

    use serde_json::json;
    use tempfile::tempdir;

    use super::{Track, identify_changes, load_existing_index};

    #[test]
    fn load_existing_index_returns_empty_for_missing_file() {
        let dir = tempdir().expect("tempdir");

        let tracks = load_existing_index(&dir.path().join("index.json"));

        assert!(tracks.is_empty());
    }

    #[test]
    fn load_existing_index_reads_tracks_and_skips_invalid_entries() {
        let dir = tempdir().expect("tempdir");
        let index_path = dir.path().join("index.json");
        fs::write(
            &index_path,
            serde_json::to_string(&json!({
                "version": 1,
                "tracks": {
                    "Artist/Album/track.flac": { "album": "Album", "mtime": 42 },
                    "Artist/Album/bad.flac": { "mtime": "bad-data" }
                }
            }))
            .expect("json"),
        )
        .expect("write");

        let tracks = load_existing_index(&index_path);

        assert_eq!(tracks.len(), 1);
        assert_eq!(
            tracks.get("Artist/Album/track.flac"),
            Some(&Track {
                album: Some("Album".to_owned()),
                mtime: Some(42),
                ..Track::default()
            })
        );
    }

    #[test]
    fn identify_changes_detects_removed_new_and_modified_files() {
        let existing_tracks = BTreeMap::from([
            (
                "Artist/Album/stale.flac".to_owned(),
                Track {
                    mtime: Some(10),
                    ..Track::default()
                },
            ),
            (
                "Artist/Album/updated.flac".to_owned(),
                Track {
                    mtime: Some(10),
                    ..Track::default()
                },
            ),
            (
                "Artist/Album/unchanged.flac".to_owned(),
                Track {
                    mtime: Some(20),
                    ..Track::default()
                },
            ),
        ]);

        let current_files = BTreeMap::from([
            (
                "Artist/Album/updated.flac".to_owned(),
                (
                    PathBuf::from("/tmp/updated.flac"),
                    SystemTime::UNIX_EPOCH + Duration::from_secs(11),
                ),
            ),
            (
                "Artist/Album/unchanged.flac".to_owned(),
                (
                    PathBuf::from("/tmp/unchanged.flac"),
                    SystemTime::UNIX_EPOCH + Duration::from_secs(20),
                ),
            ),
            (
                "Artist/Album/new.flac".to_owned(),
                (
                    PathBuf::from("/tmp/new.flac"),
                    SystemTime::UNIX_EPOCH + Duration::from_secs(30),
                ),
            ),
        ]);

        let (files_to_process, files_to_remove) =
            identify_changes(&existing_tracks, &current_files);

        assert_eq!(files_to_remove.len(), 1);
        assert!(files_to_remove.contains("Artist/Album/stale.flac"));
        assert_eq!(files_to_process.len(), 2);
        assert!(files_to_process.contains_key("Artist/Album/updated.flac"));
        assert!(files_to_process.contains_key("Artist/Album/new.flac"));
        assert!(!files_to_process.contains_key("Artist/Album/unchanged.flac"));
    }

    #[test]
    fn identify_changes_reprocesses_missing_mtime() {
        let existing_tracks =
            BTreeMap::from([("Artist/Album/track.flac".to_owned(), Track::default())]);
        let current_files = BTreeMap::from([(
            "Artist/Album/track.flac".to_owned(),
            (
                PathBuf::from("/tmp/track.flac"),
                SystemTime::UNIX_EPOCH + Duration::from_secs(10),
            ),
        )]);

        let (files_to_process, files_to_remove) =
            identify_changes(&existing_tracks, &current_files);

        assert!(files_to_remove.is_empty());
        assert!(files_to_process.contains_key("Artist/Album/track.flac"));
    }
}
