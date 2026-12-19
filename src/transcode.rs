use globwalk::DirEntry;
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use crate::fs_utils::{
    canonicalize_path, glob_pattern, modified_time, temp_sibling_path, unix_timestamp_secs,
};
use crate::tag;
use indicatif::{ProgressBar, ProgressStyle};

pub(crate) const SOURCE_EXTENSIONS: &[&str] = &["flac", "opus", "m4a"];

/// Supported output formats for the transcode workflow.
#[derive(Copy, Clone)]
pub enum TranscodeFormat {
    Aac {
        mode: AacBitrateMode,
        /// Embed the source's cover art in each file, in addition to the folder `cover.jpg`.
        embed_cover: bool,
    },
    Opus {
        bitrate_kbps: Option<u32>,
    },
    Mp3,
    Flac,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum AacBitrateMode {
    /// True VBR at an encoder quality level (0-127).
    Vbr {
        quality: u8,
    },
    Cbr {
        bitrate_kbps: u32,
    },
}

/// TVBR quality step that averages roughly 128 kbps for stereo music.
pub const DEFAULT_AAC_VBR_QUALITY: u8 = 63;

fn target_path(dest_path: &Path, relative: &Path, format: TranscodeFormat) -> PathBuf {
    match format {
        TranscodeFormat::Aac { .. } => dest_path.join(relative).with_extension("m4a"),
        TranscodeFormat::Opus { .. } => dest_path.join(relative).with_extension("opus"),
        TranscodeFormat::Mp3 => dest_path.join(relative).with_extension("mp3"),
        TranscodeFormat::Flac => dest_path.join(relative).with_extension("flac"),
    }
}

fn touch_parents(path: &Path) -> Result<(), std::io::Error> {
    let mut current_path = PathBuf::new();
    let times = fs::FileTimes::new().set_modified(SystemTime::now());
    for component in path.components() {
        current_path.push(component);
        if let Some(parent) = current_path.parent() {
            let _ = fs::set_times(parent, times);
        }
    }
    Ok(())
}

fn needs_transcode(source_time: Option<SystemTime>, target_time: Option<SystemTime>) -> bool {
    match (source_time, target_time) {
        (Some(source), Some(target)) => unix_timestamp_secs(source) > unix_timestamp_secs(target),
        (Some(_), None) => true,
        _ => false,
    }
}

fn aac_encoder_args(mode: AacBitrateMode) -> Vec<String> {
    // afconvert ignores -b in true VBR mode, so VBR is driven by vbrq instead.
    let mut args = match mode {
        AacBitrateMode::Vbr { quality } => vec![
            "-s".to_owned(),
            "3".to_owned(),
            "-ue".to_owned(),
            "vbrq".to_owned(),
            quality.to_string(),
        ],
        AacBitrateMode::Cbr { bitrate_kbps } => vec![
            "-s".to_owned(),
            "0".to_owned(),
            "-b".to_owned(),
            (u64::from(bitrate_kbps) * 1000).to_string(),
        ],
    };
    // Highest encoder quality (slowest search).
    args.push("-q".to_owned());
    args.push("127".to_owned());
    args
}

fn opus_encoder_args(bitrate_kbps: Option<u32>) -> Vec<String> {
    match bitrate_kbps {
        Some(bitrate_kbps) => vec!["-b:a".to_owned(), format!("{}k", bitrate_kbps)],
        None => Vec::new(),
    }
}

fn transcode_file(source: &Path, dest: &Path, format: TranscodeFormat) -> io::Result<()> {
    let parent = dest.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("destination has no parent directory: {}", dest.display()),
        )
    })?;
    fs::create_dir_all(parent)?;

    let tmp = temp_sibling_path(dest, "tmp");
    let source_meta = fs::metadata(source)?;

    let child = match format {
        TranscodeFormat::Opus { bitrate_kbps } => {
            let mut command = std::process::Command::new("ffmpeg");
            command
                .arg("-y")
                .arg("-loglevel")
                .arg("quiet")
                .arg("-i")
                .arg(source)
                .arg("-c:a")
                .arg("libopus")
                .arg("-map")
                .arg("a:0");
            for arg in opus_encoder_args(bitrate_kbps) {
                command.arg(arg);
            }
            command.arg("-f").arg("opus").arg(tmp.as_path()).spawn()
        }
        TranscodeFormat::Aac { mode, .. } => {
            let mut command = std::process::Command::new("afconvert");
            command.arg("-d").arg("aac").arg("-f").arg("m4af");
            for arg in aac_encoder_args(mode) {
                command.arg(arg);
            }
            command.arg(source).arg(tmp.as_path()).spawn()
        }
        TranscodeFormat::Mp3 => std::process::Command::new("ffmpeg")
            .arg("-y")
            .arg("-loglevel")
            .arg("quiet")
            .arg("-i")
            .arg(source)
            .arg("-map_metadata")
            .arg("0")
            .arg("-id3v2_version")
            .arg("3")
            // Exclude stream 0:1 (embedded cover art video stream); cover.jpg is extracted separately.
            .arg("-map")
            .arg("0")
            .arg("-map")
            .arg("-0:1")
            .arg("-q:a")
            .arg("5")
            .arg("-f")
            .arg("mp3")
            .arg(tmp.as_path())
            .spawn(),
        TranscodeFormat::Flac => std::process::Command::new("ffmpeg")
            .arg("-y")
            .arg("-loglevel")
            .arg("quiet")
            .arg("-i")
            .arg(source)
            .arg("-map_metadata")
            .arg("0")
            // Exclude stream 0:1 (embedded cover art video stream); cover.jpg is extracted separately.
            .arg("-map")
            .arg("0")
            .arg("-map")
            .arg("-0:1")
            .arg("-c:a")
            .arg("flac")
            .arg("-f")
            .arg("flac")
            .arg(tmp.as_path())
            .spawn(),
    };
    let output = match child.and_then(|c| c.wait_with_output()) {
        Ok(output) => output,
        Err(err) => {
            fs::remove_file(&tmp).ok();
            return Err(err);
        }
    };
    if !output.status.success() {
        fs::remove_file(&tmp).ok();
        return Err(io::Error::other(format!(
            "encoder exited with {}",
            output.status
        )));
    }
    if let TranscodeFormat::Aac { embed_cover, .. } = format
        && let Err(e) = tag::copy(source, &tmp, embed_cover)
    {
        fs::remove_file(&tmp).ok();
        return Err(io::Error::other(format!("copying tags: {:?}", e)));
    }

    let mtime = source_meta.modified()?;
    if let Err(err) = fs::set_times(&tmp, fs::FileTimes::new().set_modified(mtime)) {
        fs::remove_file(&tmp).ok();
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, dest) {
        fs::remove_file(&tmp).ok();
        return Err(err);
    }
    touch_parents(dest)?;

    Ok(())
}

fn extract_cover(source: &Path, dest: &Path) -> io::Result<()> {
    let parent = dest.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("cover path has no parent directory: {}", dest.display()),
        )
    })?;
    fs::create_dir_all(parent)?;

    let tmp = temp_sibling_path(dest, "jpg");
    let output = match std::process::Command::new("ffmpeg")
        .arg("-y")
        .arg("-loglevel")
        .arg("quiet")
        .arg("-i")
        .arg(source)
        .arg("-an")
        .arg(&tmp)
        .spawn()
        .and_then(|c| c.wait_with_output())
    {
        Ok(output) => output,
        Err(err) => {
            fs::remove_file(&tmp).ok();
            return Err(err);
        }
    };
    if !output.status.success() {
        fs::remove_file(&tmp).ok();
        return Err(io::Error::other(format!(
            "cover extraction exited with {}",
            output.status
        )));
    }
    if let Err(err) = fs::rename(&tmp, dest) {
        fs::remove_file(&tmp).ok();
        return Err(err);
    }
    Ok(())
}

fn collect_cover_jobs(
    entries: &[(PathBuf, PathBuf, Option<SystemTime>)],
) -> Vec<(PathBuf, Vec<PathBuf>)> {
    let mut by_cover: BTreeMap<PathBuf, Vec<(PathBuf, SystemTime)>> = BTreeMap::new();
    for (source, cover, source_time) in entries {
        let Some(source_time) = *source_time else {
            continue;
        };
        by_cover
            .entry(cover.clone())
            .or_default()
            .push((source.clone(), source_time));
    }

    by_cover
        .into_iter()
        .filter_map(|(cover, mut sources)| {
            sources.sort_by_key(|(_, time)| std::cmp::Reverse(*time));
            let newest_time = sources.first().map(|(_, time)| *time);
            let cover_meta = modified_time(&cover);
            if needs_transcode(newest_time, cover_meta) {
                let candidates = sources.into_iter().map(|(source, _)| source).collect();
                Some((cover, candidates))
            } else {
                None
            }
        })
        .collect()
}

/// Transcodes supported source files into a destination tree atomically.
///
/// Skips targets whose mtime is up to date at whole-second precision, preserves source mtimes,
/// and extracts one `cover.jpg` per album folder (skipped under `dry_run`).
pub fn transcode(
    source_paths: &[PathBuf],
    dest_dir: &Path,
    dry_run: bool,
    format: TranscodeFormat,
) -> io::Result<()> {
    let canonicals = source_paths
        .iter()
        .map(canonicalize_path)
        .collect::<io::Result<Vec<_>>>()?;

    for canonical in &canonicals {
        println!("processing {}", canonical.display());
    }

    for canonical_path in canonicals {
        let pattern = glob_pattern(&canonical_path, SOURCE_EXTENSIONS);
        let mut matches = globwalk::glob(&pattern)
            .map_err(|err| io::Error::other(format!("glob error: {err}")))?
            .filter_map(Result::ok)
            .collect::<Vec<DirEntry>>();
        matches.sort_by(|a, b| a.path().cmp(b.path()));

        // Collect per-album cover jobs (deduplicated to avoid concurrent writes to the same
        // cover.jpg) and files that need transcoding so the progress bar reflects actual work.
        let scanned = matches
            .into_par_iter()
            .filter_map(|entry| {
                let source_meta = modified_time(entry.path());
                let relative = entry.path().strip_prefix(&canonical_path).ok()?;
                let cover = dest_dir
                    .join(relative)
                    .with_file_name("cover")
                    .with_extension("jpg");
                let target = target_path(dest_dir, relative, format);
                let target_meta = modified_time(&target);
                let transcode_job = if needs_transcode(source_meta, target_meta) {
                    Some((
                        entry.path().to_path_buf(),
                        target,
                        relative.to_string_lossy().into_owned(),
                    ))
                } else {
                    None
                };
                Some((
                    (entry.path().to_path_buf(), cover, source_meta),
                    transcode_job,
                ))
            })
            .collect::<Vec<_>>();

        let mut cover_candidates = Vec::with_capacity(scanned.len());
        let mut jobs = Vec::new();
        for (cover_candidate, transcode_job) in scanned {
            cover_candidates.push(cover_candidate);
            if let Some(job) = transcode_job {
                jobs.push(job);
            }
        }

        if !dry_run {
            let cover_jobs = collect_cover_jobs(&cover_candidates);
            cover_jobs.into_par_iter().for_each(|(cover, sources)| {
                for source in sources {
                    if extract_cover(&source, &cover).is_ok() {
                        break;
                    }
                }
            });
        }

        let pb = Arc::new(ProgressBar::new(jobs.len() as u64));
        pb.set_style(
            ProgressStyle::default_bar()
                .template(
                    "{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} {msg}",
                )
                .expect("valid progress bar template")
                .progress_chars("█▉▊▋▌▍▎▏  "),
        );
        pb.set_message("Transcoding...");

        let pb_clone = pb.clone();
        jobs.into_par_iter()
            .for_each(|(source, target, file_display)| {
                pb_clone.set_message(file_display.clone());
                if !dry_run && let Err(e) = transcode_file(&source, &target, format) {
                    pb_clone.suspend(|| eprintln!("Error transcoding {}: {}", file_display, e));
                }
                pb_clone.inc(1);
            });
        pb.finish_with_message("Done");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    use crate::fs_utils::glob_pattern;

    use super::SOURCE_EXTENSIONS;
    use super::{
        AacBitrateMode, TranscodeFormat, aac_encoder_args, collect_cover_jobs, needs_transcode,
        opus_encoder_args, target_path,
    };

    #[test]
    fn target_path_uses_expected_extension_for_each_format() {
        let dest = Path::new("/tmp/output");
        let relative = Path::new("Artist/Album/track.flac");

        assert_eq!(
            target_path(
                dest,
                relative,
                TranscodeFormat::Aac {
                    mode: AacBitrateMode::Vbr { quality: 63 },
                    embed_cover: false,
                }
            ),
            dest.join("Artist/Album/track.m4a")
        );
        assert_eq!(
            target_path(dest, relative, TranscodeFormat::Opus { bitrate_kbps: None }),
            dest.join("Artist/Album/track.opus")
        );
        assert_eq!(
            target_path(dest, relative, TranscodeFormat::Mp3),
            dest.join("Artist/Album/track.mp3")
        );
        assert_eq!(
            target_path(dest, relative, TranscodeFormat::Flac),
            dest.join("Artist/Album/track.flac")
        );
    }

    #[test]
    fn source_extensions_include_apple_lossless_m4a() {
        assert_eq!(
            glob_pattern(Path::new("/tmp/music"), SOURCE_EXTENSIONS),
            "/tmp/music/**/*.{flac,opus,m4a}"
        );
    }

    #[test]
    fn needs_transcode_compares_whole_seconds_and_missing_targets() {
        let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        let same_second = SystemTime::UNIX_EPOCH + Duration::from_millis(1_000_999);
        let next_second = SystemTime::UNIX_EPOCH + Duration::from_secs(1001);

        assert!(needs_transcode(Some(base), None));
        assert!(!needs_transcode(None, None));
        assert!(!needs_transcode(Some(same_second), Some(base)));
        assert!(needs_transcode(Some(next_second), Some(base)));
        assert!(!needs_transcode(Some(base), Some(next_second)));
    }

    #[test]
    fn aac_encoder_args_set_strategy_and_rate_control() {
        assert_eq!(
            aac_encoder_args(AacBitrateMode::Vbr { quality: 63 }),
            vec!["-s", "3", "-ue", "vbrq", "63", "-q", "127"]
        );
        assert_eq!(
            aac_encoder_args(AacBitrateMode::Cbr { bitrate_kbps: 256 }),
            vec!["-s", "0", "-b", "256000", "-q", "127"]
        );
    }

    #[test]
    fn collect_cover_jobs_deduplicates_per_album_and_orders_newest_first() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cover = dir.path().join("cover.jpg");
        let older = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
        let newer = SystemTime::UNIX_EPOCH + Duration::from_secs(200);
        let track1 = dir.path().join("01.flac");
        let track2 = dir.path().join("02.flac");

        let jobs = collect_cover_jobs(&[
            (track1.clone(), cover.clone(), Some(older)),
            (track2.clone(), cover.clone(), Some(newer)),
        ]);

        assert_eq!(jobs, vec![(cover, vec![track2, track1])]);
    }

    #[test]
    fn opus_encoder_args_only_set_bitrate_when_requested() {
        assert_eq!(opus_encoder_args(None), Vec::<String>::new());
        assert_eq!(
            opus_encoder_args(Some(192)),
            vec!["-b:a".to_owned(), "192k".to_owned()]
        );
    }
}
