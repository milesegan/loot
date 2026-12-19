use std::fs::OpenOptions;
use std::path::Path;

use lofty::{
    config::{ParseOptions, ParsingMode, WriteOptions},
    file::TaggedFileExt,
    probe::Probe,
    tag::{ItemKey, Tag, TagExt},
};

use crate::error::{AppError, Result};

/// Reads the primary tag from an audio file.
pub fn read(path: &Path, read_cover: bool) -> Result<Tag> {
    let parsing_options = ParseOptions::new()
        .parsing_mode(ParsingMode::Relaxed)
        .read_cover_art(read_cover);
    let tagged_file = Probe::open(path)?
        .guess_file_type()?
        .options(parsing_options)
        .read()?;
    let tag = tagged_file.primary_tag().ok_or(AppError::ReadTag)?;
    Ok(tag.to_owned())
}

/// Copies supported tag fields from `src` into an already-created destination file.
pub fn copy(src: &Path, dest: &Path, copy_cover: bool) -> Result<()> {
    let src_tag = match read(src, copy_cover) {
        Ok(tag) => tag,
        // An untagged source has nothing to copy.
        Err(AppError::ReadTag) => return Ok(()),
        Err(e) => return Err(e),
    };

    let mut dest_file = Probe::open(dest)?.guess_file_type()?.read()?;
    let dest_tag = dest_file.primary_tag_mut().ok_or(AppError::WriteTag)?;
    for item in src_tag.items() {
        dest_tag.push(item.clone());
    }
    // Mirror publisher into ContentGroup so players that surface grouping show the label.
    if let Some(publisher) = src_tag.get_string(ItemKey::Publisher) {
        dest_tag.insert_text(ItemKey::ContentGroup, publisher.to_string());
    }
    if let Some(compilation) = src_tag.get_string(ItemKey::FlagCompilation) {
        dest_tag.insert_text(ItemKey::FlagCompilation, compilation.to_string());
    }
    if let Some(work) = src_tag.get_string(ItemKey::Work) {
        dest_tag.insert_text(ItemKey::Work, work.to_string());
    }
    if copy_cover && let Some(picture) = src_tag.pictures().first() {
        dest_tag.set_picture(0, picture.clone());
    }
    let mut output = OpenOptions::new().read(true).write(true).open(dest)?;
    match dest_tag.save_to(&mut output, WriteOptions::new()) {
        Err(e) => {
            eprintln!("{:?}", e);
            Err(AppError::WriteTag)
        }
        Ok(o) => Ok(o),
    }
}
