//! JPEG frame writer — OWNED BY AGENT R1. Port of
//! src/utils/imageWriter/jpegWriter.ts.
//!
//! The Node writer took a base64 string and decoded it before writing; every
//! caller passed `Buffer.from(frame).toString('base64')`, so the encode/decode
//! round-trip is a no-op and this port takes the raw bytes directly. Path
//! segments are the caller's raw template interpolations (Node happily wrote
//! `fod-images/mission/undefined/...` when a field was missing — kept).

use anyhow::{Context, Result};

fn validate_segment(seg: &str, name: &str) -> Result<()> {
    if seg.is_empty()
        || seg == "."
        || seg == ".."
        || seg.contains("..")
        || seg.contains('/')
        || seg.contains('\\')
        || seg.contains('\0')
    {
        anyhow::bail!("Invalid path segment for {name}: {seg:?}");
    }
    Ok(())
}

/// Write `bytes` to ./fod-images/mission/<mission>/<group>/<fod>.jpg
/// (cwd-relative, same base the image route serves). Returns the /mission/...
/// suffix like writeJpegFile returned its savePath argument.
pub async fn write_fod_jpeg(
    mission_seg: &str,
    group_seg: &str,
    fod_seg: &str,
    bytes: &[u8],
) -> Result<String> {
    validate_segment(mission_seg, "mission")?;
    validate_segment(group_seg, "group")?;
    validate_segment(fod_seg, "fod")?;

    if bytes.is_empty() {
        anyhow::bail!("Refusing to write empty JPEG for {fod_seg}");
    }

    let save_path = format!("/mission/{mission_seg}/{group_seg}/{fod_seg}.jpg");
    let dir = std::path::Path::new("./fod-images/mission")
        .join(mission_seg)
        .join(group_seg);
    tokio::fs::create_dir_all(&dir)
        .await
        .with_context(|| format!("Failed to write image file (mkdir {})", dir.display()))?;
    let file = dir.join(format!("{fod_seg}.jpg"));
    let tmp_file = dir.join(format!("{fod_seg}.jpg.tmp"));
    tokio::fs::write(&tmp_file, bytes)
        .await
        .with_context(|| format!("Failed to write temp image file ({})", tmp_file.display()))?;
    tokio::fs::rename(&tmp_file, &file)
        .await
        .with_context(|| format!("Failed to atomically publish image file ({})", file.display()))?;
    Ok(save_path)
}
