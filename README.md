# Loot

A CLI tool for managing local music libraries: normalizing file and directory names, pruning orphaned outputs, building metadata indexes, and transcoding between audio formats.

## Build

Use [Blood 0.0.23](https://github.com/anomalyco/blood/releases/tag/v0.0.23).
Transcoding requires FFmpeg on PATH with libopus and MP3 support.
AAC output also requires macOS `afconvert`.

```sh
blood pkg fetch
blood build -o ./loot
./loot --help
```

The examples assume the resulting binary is on PATH.

## Subcommands

Use existing, separate source and destination directories. The scanner skips
symbolic links and matches lowercase extensions. Normalization skips occupied
targets. When sources share a relative stem, transcoding uses the newest file.
Preview changes with `--dry-run` before syncing a destination, since transcoding
also prunes orphaned files.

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
- Prune orphaned outputs only after all audio encodes succeed.
- Skip files whose destination exists and matches or is newer at **whole-second** mtime precision.
- Encode to a sibling temporary file, apply metadata and the source file's mtime, and atomically rename into place — existing outputs remain intact on failure or interruption.
- Extract one `cover.jpg` per album folder (trying tracks newest-first until one succeeds; skipped under `--dry-run`).

Shared flags and arguments:

- `-d, --dry-run`: Preview work without writing or deleting files.
- `<source>...`: One or more source directories.
- `<destination>`: Destination directory for transcoded files.

#### `transcode-aac`

Encode M4A with macOS `afconvert`. The default is true VBR at quality 63.
Use `-q` or `--quality` for VBR (0–127), or `--mode cbr` with an optional
`-b` or `--bitrate` in kbps (64–320, default 128). Artwork stays in `cover.jpg`.

```sh
loot transcode-aac --dry-run ~/Music/Originals ~/Music/AAC
loot transcode-aac --quality 91 ~/Music/Originals ~/Music/AAC
loot transcode-aac --mode cbr --bitrate 192 ~/Music/Originals ~/Music/AAC
```

#### `transcode-aac-cbr`

Encode M4A at a fixed 256 kbps and embed the first picture from each source
track when available. This also produces the album's separate `cover.jpg`.

```sh
loot transcode-aac-cbr [--dry-run] <source>... <destination>
```

Both AAC commands copy supported fields from the primary tag, including
compilation, work, and track and disc totals. Publisher overrides grouping.
The source files are unchanged. If encoding or tagging fails, the existing
output file stays intact. Use separate destination directories for different
settings because the freshness check only compares modification times.

#### `transcode-mp3`

Transcode audio files to VBR MP3 (`-q:a 5`, ID3v2.3) via `ffmpeg`, copying metadata and selecting the first audio stream.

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

Transcode audio files to FLAC via `ffmpeg`, copying metadata and selecting the first audio stream.

```sh
loot transcode-flac [--dry-run] <source>... <destination>
```

```sh
loot transcode-flac ~/Music/Originals ~/Music/FLAC
```

## Development

```sh
blood test
blood check
blood lint
blood build -o ./loot
python3 tests/integration.py ./loot
```

The integration test creates temporary silent audio and artwork using FFmpeg.
On macOS it also checks AAC output with `afconvert` and `ffprobe`.
The lockfile pins [audio_metadata](https://github.com/milesegan/blood-audio-metadata)
for reading and writing tags and [deunicode](https://github.com/milesegan/blood-deunicode)
for filename transliteration.
