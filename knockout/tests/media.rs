//! The media paths: normalize (pixel budget, aspect, entries rewrite,
//! never-upscale) and frames (real ffmpeg, matched timestamps, crop,
//! opaque per-candidate dirs, entries.json out).

use knockout::{frames, normalize};
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

fn png(dir: &Path, name: &str, w: u32, h: u32) -> PathBuf {
    let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        w,
        h,
        image::Rgba([200, 100, 50, 255]),
    ));
    let path = dir.join(name);
    img.save(&path).unwrap();
    path
}

fn ffmpeg_available() -> bool {
    let mut cmd = Command::new("ffmpeg");
    cmd.arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    cmd.output().map(|o| o.status.success()).unwrap_or(false)
}

#[test]
fn normalize_hits_the_budget_keeping_aspect() {
    let dir = tempfile::tempdir().unwrap();
    let src = png(dir.path(), "wide.png", 2000, 1000);
    let out = dir.path().join("out");
    let res = normalize::normalize_all(&[src.clone()], &out, 589_824, None).unwrap();

    assert_eq!(res.items.len(), 1);
    let item = &res.items[0];
    assert!(item.resized);
    assert!(
        (item.dst_size.0 as u64) * (item.dst_size.1 as u64) <= 589_824,
        "{:?} px over budget",
        (item.dst_size.0 as u64) * (item.dst_size.1 as u64)
    );
    let (dw, dh) = item.dst_size;
    assert!(
        (dw as f64 / dh as f64 - 2.0).abs() < 0.02,
        "aspect drifted: {dw}x{dh}"
    );
    // the PNG on disk is the resized one
    let (w, h) = image::image_dimensions(&item.dst).unwrap();
    assert_eq!((w, h), (dw, dh));
    // original untouched
    assert_eq!(image::image_dimensions(&src).unwrap(), (2000, 1000));
}

#[test]
fn normalize_never_upscales() {
    let dir = tempfile::tempdir().unwrap();
    let src = png(dir.path(), "small.png", 100, 100);
    let out = dir.path().join("out");
    let res = normalize::normalize_all(&[src.clone()], &out, 589_824, None).unwrap();
    assert!(!res.items[0].resized);
    assert_eq!(res.items[0].dst_size, (100, 100));
    assert_eq!(image::image_dimensions(&src).unwrap(), (100, 100));
}

#[test]
fn normalize_entries_mode_rewrites_the_candidate_map() {
    let dir = tempfile::tempdir().unwrap();
    let a = png(dir.path(), "a.png", 2000, 1000);
    let b = png(dir.path(), "b.png", 800, 600);
    let entries = dir.path().join("entries.json");
    std::fs::write(
        &entries,
        serde_json::to_string_pretty(&serde_json::json!({"candidates": [
            {"label": "cand-a", "images": [a.display().to_string()]},
            {"label": "cand-b", "images": [b.display().to_string()]}
        ]}))
        .unwrap(),
    )
    .unwrap();

    let out = dir.path().join("out");
    let res = normalize::normalize_all(&[entries.clone()], &out, 589_824, None).unwrap();
    // entries in -> entries out by default
    let written = res.entries_written.expect("entries implied by entries input");
    assert_eq!(written, out.join("entries.json"));

    let new_entries: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&written).unwrap()).unwrap();
    let cands = new_entries["candidates"].as_array().unwrap();
    assert_eq!(cands.len(), 2);
    assert_eq!(cands[0]["label"], "cand-a");
    assert_eq!(cands[1]["label"], "cand-b");
    let img0 = PathBuf::from(cands[0]["images"][0].as_str().unwrap());
    let (w, h) = image::image_dimensions(&img0).unwrap();
    assert!(
        (w as u64) * (h as u64) <= 589_824,
        "entries image over budget: {w}x{h}"
    );
    // opaque flat names, not candidate names
    assert_eq!(img0.file_name().unwrap().to_str().unwrap(), "00.png");
}

#[test]
fn frames_extract_matched_pngs_with_crop_and_entries() {
    if !ffmpeg_available() {
        eprintln!("skip: ffmpeg not on PATH");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    // Two 2 s clips (320x240 and 640x480) built without lavfi: a PNG
    // sequence drawn with the image crate, encoded with mpeg4. Same
    // timestamps, matched frames.
    let mut videos = Vec::new();
    for (i, (w, h)) in [(320u32, 240u32), (640, 480)].iter().enumerate() {
        let frames_dir = dir.path().join(format!("seq{i}"));
        std::fs::create_dir_all(&frames_dir).unwrap();
        for f in 0..48u32 {
            let mut img = image::RgbaImage::from_pixel(*w, *h, image::Rgba([30, 40, 60, 255]));
            let x = (10 + f * 5).min(w - 50);
            for dy in 0..40 {
                for dx in 0..40 {
                    img.put_pixel(x + dx, 100 + dy, image::Rgba([230, 140, 30, 255]));
                }
            }
            img.save(frames_dir.join(format!("f{f:02}.png"))).unwrap();
        }
        let video = dir.path().join(format!("clip{i}.mp4"));
        let pattern = frames_dir.join("f%02d.png");
        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-hide_banner",
            "-nostdin",
            "-framerate",
            "24",
            "-i",
            pattern.to_str().unwrap(),
            "-c:v",
            "mpeg4",
            "-pix_fmt",
            "yuv420p",
            "-y",
        ])
        .arg(&video)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        assert!(cmd.output().unwrap().status.success(), "ffmpeg fixture {i}");
        videos.push(video);
    }

    let out = dir.path().join("frames");
    let entries = dir.path().join("entries.json");
    let result = frames::extract_all(
        &videos,
        &[0.5, 1.5],
        Some("160:120:0:0"),
        &out,
        Some(&entries),
    )
    .unwrap();

    assert_eq!(result.len(), 2);
    for (i, v) in result.iter().enumerate() {
        assert_eq!(v.frames.len(), 2, "video {i}");
        // opaque dir names — the blind pipeline leaks no candidate names
        let dir_name = v.frames[0].parent().unwrap().file_name().unwrap();
        assert_eq!(dir_name.to_str().unwrap(), format!("{i:02}"));
        for f in &v.frames {
            let (w, h) = image::image_dimensions(f).unwrap();
            assert_eq!((w, h), (160, 120), "{} not cropped", f.display());
        }
    }
    // entries.json maps the stems to the frames
    let entries_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&entries).unwrap()).unwrap();
    let cands = entries_json["candidates"].as_array().unwrap();
    assert_eq!(cands[0]["label"], "clip0");
    assert_eq!(cands[1]["label"], "clip1");
    assert_eq!(cands[0]["images"].as_array().unwrap().len(), 2);

    // a timestamp past the end is an error, not a silent empty frame
    let err = frames::extract_all(&videos, &[9.0], None, &dir.path().join("f2"), None)
        .unwrap_err();
    assert!(err.contains("no frame at 9s") || err.contains("ffmpeg failed"), "{err}");
}