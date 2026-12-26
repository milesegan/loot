"""Run with python3 tests/integration.py ./loot. Uses temporary silent audio."""
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

binary = Path(sys.argv[1]).resolve()


def run(*args, ok=True):
    result = subprocess.run([binary, *args], capture_output=True, text=True)
    assert (result.returncode == 0) == ok, (args, result.stdout, result.stderr)
    return result.stdout


def ffmpeg(*args):
    subprocess.run(["ffmpeg", "-nostdin", "-loglevel", "error", *args], check=True)


with TemporaryDirectory() as tmp:
    base = Path(tmp)
    src, other, dest = base / "source", base / "other", base / "output"
    for directory in (src, other, dest):
        directory.mkdir()
    audio = src / "original.flac"
    ffmpeg("-f", "lavfi", "-i", "anullsrc", "-t", "2",
           "-metadata", "title=My Song", "-metadata", "album=AC/DC",
           "-metadata", "artist=The Björk", "-metadata", "track=3/10", audio)
    run("norm", "-d", src)
    assert list(src.iterdir()) == [audio]
    run("norm", src)
    song = src / "bjork/ac_dc/03_my_song.flac"
    assert song.exists()
    # A differently cased target may already refer to this file.
    song.rename(song.with_name("03_My_Song.flac"))
    run("norm", src)
    assert song.name in os.listdir(song.parent)
    alias = base / "SOURCE"
    if alias.exists() and alias.samefile(src):
        run("prune", src, alias, ok=False)
        run("prune", src, alias / "bjork", ok=False)
        run("prune", song.parent, alias, ok=False)
        assert song.exists()
    # Multiple sources may spell the same output differently on macOS.
    first, second, merged = base / "first", base / "second", base / "merged"
    for d in (first, second, merged):
        d.mkdir()
    (first / "Song.flac").write_bytes(song.read_bytes())
    (second / "song.flac").write_bytes(song.read_bytes())
    os.utime(first / "Song.flac", (1000000000, 1000000000))
    os.utime(second / "song.flac", (1100000000, 1100000000))
    expected = 1 if (base / "MERGED").exists() else 2
    assert f"Transcoding {expected} files" in run("transcode-flac", first, second, merged)
    assert len(list(merged.glob("*.flac"))) == expected
    assert int((merged / "song.flac").stat().st_mtime) == 1100000000
    assert "Transcoding 0 files" in run("transcode-flac", second, first, merged)
    cache = src / "index.json"
    run("index", "--dry-run", src)
    assert not cache.exists()
    run("index", src)
    data = json.loads(cache.read_text())
    assert data["version"] == 1
    record = data["tracks"]["bjork/ac_dc/03_my_song.flac"]
    assert record["artist"] == "The Björk" and record["trackNumberTotal"] == 10
    assert record["duration"] == 2 and "diskNumber" not in record
    record["artist"] = "cached"
    data["tracks"]["gone.wav"] = {}
    cache.write_text(json.dumps(data))
    run("index", src)
    assert "cached" in cache.read_text() and "gone.wav" not in cache.read_text()
    run("index", "--force", src)
    assert "cached" not in cache.read_text()

    orphan = dest / "orphan.mp3"
    orphan.touch()
    run("prune", src, base / "missing", dest, ok=False)
    run("prune", src, src, ok=False)
    run("prune", dest, ok=False)
    run("transcode-mp3", "-d", src, dest)
    assert list(dest.iterdir()) == [orphan]
    missing = subprocess.run([binary, "transcode-mp3", src, dest],
                             env={**os.environ, "PATH": str(other)}, capture_output=True)
    assert missing.returncode != 0 and orphan.exists()
    (other / "orphan.m4a").touch()
    run("prune", src, other, dest)
    assert orphan.exists()
    link = src / "orphan.m4a"
    link.symlink_to(other / "orphan.m4a")
    run("prune", src, dest)
    assert orphan.exists()
    link.unlink()
    run("prune", src, dest)
    assert not orphan.exists()
    linked = dest / "bjork"
    linked.symlink_to(other, target_is_directory=True)
    run("transcode-flac", src, dest, ok=False)
    assert not (other / "ac_dc").exists()
    linked.unlink()

    # Keep the artwork on the older track to exercise newest-first fallback.
    cover = song.parent / "older.flac"
    ffmpeg("-i", song, "-f", "lavfi", "-i", "color=blue:s=64x64",
           "-map", "0:a", "-map", "1:v", "-c:a", "copy", "-c:v", "mjpeg",
           "-frames:v", "1", "-disposition:v", "attached_pic", cover)
    os.utime(cover, (1000000000, 1000000000))
    folder = dest / "bjork/ac_dc"
    for codec in ("mp3", "flac", "opus"):
        args = ["transcode-" + codec]
        if codec == "opus":
            args.extend(["-b", "128"])
        run(*args, src, dest)
        out = folder / ("03_my_song." + codec)
        assert out.stat().st_size and int(out.stat().st_mtime) == int(song.stat().st_mtime)
        assert (folder / "cover.jpg").read_bytes().startswith(b"\xff\xd8")
        assert "Transcoding 0 files" in run(*args, src, dest)
    previous = out.read_bytes()
    orphan.touch()
    song.write_bytes(b"invalid audio")
    os.utime(song, (1100000000, 1100000000))
    run("index", src)
    assert "bjork/ac_dc/03_my_song.flac" not in json.loads(cache.read_text())["tracks"]
    os.utime(out, (1000000000, 1000000000))
    run("transcode-opus", src, dest, ok=False)
    assert orphan.exists()
    assert out.read_bytes() == previous and not list(folder.glob(".*"))

    # AAC options must be validated before pruning.
    orphan.touch()
    for options in (["-b", "64"], ["--mode", "cbr", "-q", "1"], ["-q", "128"],
                    ["--mode", "cbr", "-b", "63"], ["--mode", "other"]):
        run("transcode-aac", *options, src, dest, ok=False)
        assert orphan.exists()
    run("transcode-aac-cbr", "-d", src, dest)
    assert orphan.exists()

    if sys.platform == "darwin":
        inputs = base / "aac-input"
        inputs.mkdir()
        tagged = inputs / "tagged.flac"
        ffmpeg("-i", cover, "-map", "0", "-c", "copy", "-metadata", "disc=2/4",
               "-metadata", "publisher=Test Label", "-metadata", "work=Suite",
               "-metadata", "compilation=1", tagged)
        for name, args, art in [
            ("vbr", ["transcode-aac", "--quality", "91"], False),
            ("cbr", ["transcode-aac", "--mode", "cbr", "--bitrate", "192"], False),
            ("embedded", ["transcode-aac-cbr"], True),
        ]:
            output = base / name
            output.mkdir()
            run(*args, inputs, output)
            m4a = output / "tagged.m4a"
            assert int(m4a.stat().st_mtime) == int(tagged.stat().st_mtime)
            assert (output / "cover.jpg").exists()
            streams = json.loads(subprocess.check_output([
                "ffprobe", "-v", "error", "-show_streams", "-of", "json", m4a
            ]))["streams"]
            assert streams[0]["codec_name"] == "aac"
            assert any(s["disposition"]["attached_pic"] for s in streams) == art
            ffmpeg("-i", m4a, "-map", "0:a:0", "-f", "null", "-")
            run("index", output)
            track = json.loads((output / "index.json").read_text())["tracks"][m4a.name]
            assert track["artist"] == "The Björk" and track["title"] == "My Song"
            assert track["trackNumber"] == 3 and track["trackNumberTotal"] == 10
            assert track["diskNumber"] == 2 and track["diskNumberTotal"] == 4
            assert track["compilation"] and track["work"] == "Suite"
            assert track["grouping"] == "Test Label"
            assert "Transcoding 0 files" in run(*args, inputs, output)

        # MP4 has a 16-bit track number. Encoding succeeds but tagging fails.
        before = m4a.read_bytes()
        ffmpeg("-y", "-i", cover, "-map", "0:a", "-c", "copy", "-metadata", "track=70000", tagged)
        os.utime(m4a, (1000000000, 1000000000))
        run("transcode-aac-cbr", inputs, output, ok=False)
        assert m4a.read_bytes() == before and not list(output.glob(".*"))
print("Integration checks passed")
