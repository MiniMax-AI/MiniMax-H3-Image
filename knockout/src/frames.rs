use std::path::{Path, PathBuf};
use std::process::Command;

/// One video's extracted frames.
#[derive(Debug)]
pub struct VideoFrames {
    pub video: PathBuf,
    pub label: String,
    pub frames: Vec<PathBuf>,
}

#[cfg(windows)]
use std::os::windows::process::CommandExt;

/// Extract one frame: seek to `t` seconds, one PNG out.
fn extract_one(video: &Path, t: f64, crop: Option<&str>, png: &Path) -> Result<(), String> {
    let mut cmd = Command::new("ffmpeg");
    cmd.arg("-hide_banner")
        .arg("-nostdin")
        .arg("-ss")
        .arg(t.to_string())
        .arg("-i")
        .arg(video)
        .arg("-frames:v")
        .arg("1");
    if let Some(c) = crop {
        cmd.arg("-vf").arg(format!("crop={c}"));
    }
    cmd.arg("-y").arg(png);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let out = cmd
        .output()
        .map_err(|e| format!("ffmpeg: {e} (is ffmpeg on PATH?)"))?;
    if !out.status.success() {
        let tail: String = String::from_utf8_lossy(&out.stderr)
            .lines()
            .rev()
            .take(3)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        return Err(format!(
            "ffmpeg failed on {} @ {}s:\n{tail}",
            video.display(),
            t
        ));
    }
    let len = std::fs::metadata(png).map(|m| m.len()).unwrap_or(0);
    if len == 0 {
        return Err(format!(
            "no frame at {}s in {} (video shorter than the timestamp?)",
            t,
            video.display()
        ));
    }
    Ok(())
}

/// Matched frames across candidates: same timestamps, same crop, PNG, into
/// `<out>/<NN>/` per video (NN = input order — opaque on purpose, the blind
/// pipeline must not leak candidate names through directory names).
/// Returns per-video frame lists; writes entries.json when asked.
pub fn extract_all(
    videos: &[PathBuf],
    times: &[f64],
    crop: Option<&str>,
    out: &Path,
    entries_out: Option<&Path>,
) -> Result<Vec<VideoFrames>, String> {
    if times.is_empty() {
        return Err("no timestamps — pass --times 0.5,1.5,...".into());
    }
    let mut result = Vec::new();
    for (i, video) in videos.iter().enumerate() {
        let stem = video
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("video{i}"));
        let dir = out.join(format!("{i:02}"));
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut frames = Vec::new();
        for (k, t) in times.iter().enumerate() {
            let png = dir.join(format!("{k:02}.png"));
            extract_one(video, *t, crop, &png)?;
            frames.push(png);
        }
        result.push(VideoFrames {
            video: video.clone(),
            label: stem,
            frames,
        });
    }
    if let Some(entries_path) = entries_out {
        let entries = serde_json::json!({
            "candidates": result.iter().map(|v| serde_json::json!({
                "label": v.label,
                "images": v.frames.iter().map(|f| {
                    f.canonicalize().unwrap_or_else(|_| f.clone())
                        .display().to_string()
                }).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        });
        crate::write_json(entries_path, &entries)?;
    }
    Ok(result)
}