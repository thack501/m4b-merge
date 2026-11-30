//! Regression: tagging a file whose QuickTime chapter track samples live in
//! an earlier `mdat` than the last top-level `mdat` corrupts the file.
//!
//! mp4ameta's `write_tag` keeps only the LAST `mdat` it sees and uses it as
//! the home of the chapter track media data: the old chapter samples are
//! removed from wherever the old stco/co64 points (the big `mdat`), but the
//! `mdat` length fix-up and the appended new samples go to the last `mdat`.
//! With a trailing empty `mdat` before `moov`, the big `mdat` keeps a stale
//! size and the next top-level walk lands inside `moov`.

use std::path::Path;
use std::process::Command;
use std::time::Duration;
use tempfile::TempDir;

fn ffmpeg_available() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn create_test_m4b(path: &Path, duration_secs: u32) {
    let status = Command::new("ffmpeg")
        .args(["-f", "lavfi", "-i", "anullsrc=r=44100:cl=mono"])
        .args(["-t", &duration_secs.to_string()])
        .args(["-c:a", "aac", "-b:a", "64k", "-y"])
        .arg(path)
        .status()
        .expect("Failed to run FFmpeg");
    assert!(status.success(), "FFmpeg failed to create test M4B file");
}

fn chapters() -> Vec<m4b_merge::metadata::Chapter> {
    let secs = Duration::from_secs;
    vec![
        m4b_merge::metadata::Chapter::new("Opening Credits", secs(0), secs(10)),
        m4b_merge::metadata::Chapter::new("Chapter 1", secs(10), secs(20)),
        m4b_merge::metadata::Chapter::new("Chapter 2", secs(30), secs(30)),
    ]
}

/// Top-level atoms as (fourcc, position, size). Panics on a size that does
/// not fit the file, which is the corruption signature.
fn top_level_atoms(bytes: &[u8]) -> Vec<(String, usize, usize)> {
    let mut atoms = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        assert!(pos + 8 <= bytes.len(), "truncated atom head at {pos}");
        let size = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
        let fourcc = String::from_utf8_lossy(&bytes[pos + 4..pos + 8]).into_owned();
        assert!(size >= 8, "atom {fourcc:?} at {pos} has size {size}");
        assert!(
            pos + size <= bytes.len(),
            "atom {fourcc:?} at {pos} size {size} overruns file of {} bytes",
            bytes.len()
        );
        atoms.push((fourcc, pos, size));
        pos += size;
    }
    atoms
}

/// Insert an empty 8-byte `mdat` directly before `moov`. Chunk offsets all
/// point before `moov`, so they stay valid.
fn insert_empty_mdat_before_moov(path: &Path) {
    let bytes = std::fs::read(path).unwrap();
    let moov_pos = top_level_atoms(&bytes)
        .into_iter()
        .find(|(fourcc, _, _)| fourcc == "moov")
        .map(|(_, pos, _)| pos)
        .expect("fixture has no moov");
    let mut out = bytes[..moov_pos].to_vec();
    out.extend_from_slice(&[0, 0, 0, 8, b'm', b'd', b'a', b't']);
    out.extend_from_slice(&bytes[moov_pos..]);
    std::fs::write(path, out).unwrap();
}

/// The engine's sequence: tag metadata, then embed chapters. After every step
/// the file must parse top to bottom and re-read with mp4ameta.
fn run_sequence(path: &Path) {
    let assert_clean = |step: &str| {
        let bytes = std::fs::read(path).unwrap();
        top_level_atoms(&bytes);
        mp4ameta::Tag::read_from_path(path)
            .unwrap_or_else(|e| panic!("re-read after {step} failed: {e}"));
    };

    assert_clean("fixture");

    let mut tag = mp4ameta::Tag::read_from_path(path).unwrap();
    tag.set_title("A Book");
    tag.set_comment("A long description with the word legend in it");
    tag.write_to_path(path).expect("metadata write failed");
    assert_clean("metadata write");

    let tagger = m4b_merge::tagging::Tagger::new();
    tagger.embed_chapters(path, &chapters()).expect("chapter embed failed");
    assert_clean("chapter embed");

    let read = m4b_merge::chapters::read_chapters(path, None).unwrap();
    assert_eq!(read.len(), 3);
}

#[test]
fn tag_then_chapters_with_trailing_empty_mdat() {
    if !ffmpeg_available() {
        eprintln!("ffmpeg not available, skipping");
        return;
    }
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("book.m4b");
    create_test_m4b(&path, 60);
    // Existing chapter track whose samples live in the big mdat.
    let tagger = m4b_merge::tagging::Tagger::new();
    tagger.embed_chapters(&path, &chapters()).unwrap();
    insert_empty_mdat_before_moov(&path);
    run_sequence(&path);
}

/// Control: same sequence, same chapters, no trailing empty `mdat`.
#[test]
fn tag_then_chapters_with_single_mdat_control() {
    if !ffmpeg_available() {
        eprintln!("ffmpeg not available, skipping");
        return;
    }
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("book.m4b");
    create_test_m4b(&path, 60);
    let tagger = m4b_merge::tagging::Tagger::new();
    tagger.embed_chapters(&path, &chapters()).unwrap();
    run_sequence(&path);
}
