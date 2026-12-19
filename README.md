# Loot

A CLI tool for managing local music libraries: normalizing file and directory names, pruning orphaned outputs, building metadata indexes, and transcoding between audio formats.

## Requirements

- **Rust** toolchain (edition 2024) to build from source
- **`ffmpeg`** for MP3, Opus, FLAC, and album cover art extraction
- **macOS `afconvert`** for AAC transcoding (`transcode-aac` and `transcode-aac-cbr`)

## Installation

```sh
cargo install --path .
```

## Subcommands

### `norm`

Rename audio files (`.flac`, `.opus`, `.m4a`, `.mp3`) into a normalized directory layout:

```text
<artist>/<album>/[disc-]NN_<title>.<ext>
```

- Strips punctuation and diacritics (ASCII transliteration) and replaces spaces/slashes with `_`.
- Drops a leading `the_` from artist directory names.
- Places compilations under `various/`.

**Usage:**

```sh
loot norm [--dry-run] <path>
```

- `-d, --dry-run`: Preview renames without modifying files.
- `<path>`: Root directory to normalize.

**Example:**

```sh
loot norm ~/Music/Library
```

---

### `prune`

Remove orphaned transcoded files (`.mp3`, `.opus`, `.m4a`, `.flac`) from `<destination>` when no matching source file (`.flac`, `.opus`, `.m4a`) exists at the same relative path in any `<source>` directory.

**Usage:**

```sh
loot prune [--dry-run] <source>... <destination>
```

- `-d, --dry-run`: Preview deletions without removing files.
- `<source>...`: One or more source directories.
- `<destination>`: Destination directory to prune.

**Example:**

```sh
loot prune ~/Music/Originals ~/Music/Other ~/Music/Compressed
```

---

### `index`

Scan a directory tree for audio files (`.mp3`, `.flac`, `.wav`, `.m4a`, `.aac`, `.ogg`, `.opus`, `.wv`, `.ape`) and write an incremental `index.json` inside `<path>`.

- Uses `version: 1` with camelCase track fields and deterministically sorted keys.
- Compares file modification times at whole-second precision and only re-reads new or changed files.
- Drops invalid entries on load so they are re-indexed instead of discarding the whole file.
- Writes `index.json` atomically via a sibling temporary file and rename.

**Usage:**

```sh
loot index [--dry-run] [--force] <path>
```

- `-d, --dry-run`: Preview what would be indexed without writing `index.json`.
- `-f, --force`: Rebuild the index from scratch, ignoring any existing `index.json`.
- `<path>`: Directory to index.

**Example:**

```sh
loot index ~/Music/Library
```

---

### Transcoding (`transcode-*`)

All transcode commands share the same workflow:

- Process source files with `.flac`, `.opus`, and Apple Lossless `.m4a` extensions.
- Run `prune` on `<destination>` first, removing orphaned outputs with no matching source.
- Skip files whose destination exists and matches or is newer at **whole-second** mtime precision.
- Encode to a sibling temporary file, apply metadata and the source file's mtime, and atomically rename into place — existing outputs remain intact on failure or interruption.
- Extract one `cover.jpg` per album folder (trying tracks newest-first until one succeeds; skipped under `--dry-run`).

Shared flags and arguments:

- `-d, --dry-run`: Preview work without writing or deleting files.
- `<source>...`: One or more source directories.
- `<destination>`: Destination directory for transcoded files.

#### `transcode-aac`

Transcode audio files to AAC (`.m4a`) via `afconvert` without embedding cover art in individual tracks (`cover.jpg` is still extracted per album). Tags are copied with `lofty`.

```sh
loot transcode-aac [--dry-run] [--mode <vbr|cbr>] [--quality <0-127>] [--bitrate <KBPS>] <source>... <destination>
```

- `--mode`: Rate-control mode, `vbr` (true VBR) or `cbr` (default: `vbr`).
- `-q, --quality`: True VBR quality, `0`-`127` (`vbr` only; default: `63`, roughly 128 kbps stereo). `afconvert` uses 15 steps: `0, 9, 18, 27, 36, 45, 54, 63, 73, 82, 91, 100, 109, 118, 127`.
- `-b, --bitrate`: CBR bitrate in kbps, `64`-`320` (`cbr` only; default: `128`).

```sh
loot transcode-aac ~/Music/Originals ~/Music/AAC
loot transcode-aac --quality 91 ~/Music/Originals ~/Music/AAC
loot transcode-aac --mode cbr --bitrate 256 ~/Music/Originals ~/Music/AAC
```

#### `transcode-aac-cbr`

Transcode audio files to 256 kbps CBR AAC (`.m4a`) via `afconvert`, embedding cover art into each track in addition to extracting `cover.jpg`.

```sh
loot transcode-aac-cbr [--dry-run] <source>... <destination>
```

```sh
loot transcode-aac-cbr ~/Music/Originals ~/Music/AAC
```

#### `transcode-mp3`

Transcode audio files to VBR MP3 (`-q:a 5`, ID3v2.3) via `ffmpeg`, copying metadata and dropping embedded cover video streams (`-map -0:1`).

```sh
loot transcode-mp3 [--dry-run] <source>... <destination>
```

```sh
loot transcode-mp3 ~/Music/Originals ~/Music/MP3
```

#### `transcode-opus`

Transcode audio files to Opus via `ffmpeg`, mapping only the primary audio stream (`-map a:0`).

```sh
loot transcode-opus [--dry-run] [--bitrate <KBPS>] <source>... <destination>
```

- `-b, --bitrate`: Target bitrate in kbps (default: native encoder bitrate).

```sh
loot transcode-opus ~/Music/Originals ~/Music/Opus
loot transcode-opus --bitrate 160 ~/Music/Originals ~/Music/Opus
```

#### `transcode-flac`

Transcode audio files to FLAC via `ffmpeg`, copying metadata and dropping embedded cover video streams (`-map -0:1`).

```sh
loot transcode-flac [--dry-run] <source>... <destination>
```

```sh
loot transcode-flac ~/Music/Originals ~/Music/FLAC
```

## Development

All Rust, Clippy (`clippy::all`), and unused-dependency warnings are denied via `[lints]` in `Cargo.toml`.

```sh
cargo fmt --check
cargo clippy --all-targets
cargo build --release
cargo test
```
