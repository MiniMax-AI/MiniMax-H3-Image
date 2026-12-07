use crate::types::Entries;
use std::path::{Path, PathBuf};

pub struct NormItem {
    pub index: usize,
    pub label: String,
    pub src: PathBuf,
    pub dst: PathBuf,
    pub src_size: (u32, u32),
    pub dst_size: (u32, u32),
    pub resized: bool,
}

pub struct NormalizeOut {
    pub items: Vec<NormItem>,
    pub entries_written: Option<PathBuf>,
}

/// Expand inputs to (label, image) pairs: an `.json` input is an entries file
/// (one entry per candidate); anything else is a single image (label = stem).
fn expand(inputs: &[PathBuf]) -> Result<(Vec<(String, PathBuf)>, bool), String> {
    let mut items = Vec::new();
    let mut saw_entries = false;
    for input in inputs {
        if input.extension().and_then(|e| e.to_str()) == Some("json") {
            saw_entries = true;
            let text = std::fs::read_to_string(input)
                .map_err(|e| format!("{}: {e}", input.display()))?;
            let entries: Entries = serde_json::from_str(&text)
                .map_err(|e| format!("{}: {e}", input.display()))?;
            for c in &entries.candidates {
                for img in &c.images {
                    items.push((c.label.clone(), PathBuf::from(img)));
                }
            }
        } else {
            let stem = input
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| format!("img{}", items.len()));
            items.push((stem, input.clone()));
        }
    }
    Ok((items, saw_entries))
}

/// Resize one image to fit the total-pixel budget (never upscale), Lanczos3,
/// out as PNG. Returns (w, h, resized).
fn normalize_one(src: &Path, dst: &Path, budget: u64) -> Result<(u32, u32, bool), String> {
    let img = image::open(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 || budget == 0 {
        return Err(format!("{}: degenerate {}x{}", src.display(), w, h));
    }
    let (nw, nh, resized) = if (w as u64) * (h as u64) > budget {
        let scale = (budget as f64 / (w as f64 * h as f64)).sqrt();
        let mut nw = ((w as f64 * scale).round() as u32).max(1);
        let mut nh = ((h as f64 * scale).round() as u32).max(1);
        // rounding can overshoot a pixel or two; trim the larger dimension
        while (nw as u64) * (nh as u64) > budget && (nw > 1 || nh > 1) {
            if nw >= nh {
                nw -= 1;
            } else {
                nh -= 1;
            }
        }
        (nw, nh, true)
    } else {
        (w, h, false)
    };
    let out = if resized {
        img.resize(nw, nh, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    out.save(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    Ok((nw, nh, resized))
}

/// Normalize every input image into `<out>/<NN>.png` (NN = input order,
/// opaque so the blind pipeline leaks no candidate names). Originals are
/// untouched. Entries input (or --entries) rewrites the candidate map.
pub fn normalize_all(
    inputs: &[PathBuf],
    out: &Path,
    budget: u64,
    entries_out: Option<&Path>,
) -> Result<NormalizeOut, String> {
    let (items, saw_entries) = expand(inputs)?;
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;

    let mut result = Vec::new();
    for (i, (label, src)) in items.iter().enumerate() {
        let dst = out.join(format!("{i:02}.png"));
        let (dw, dh, resized) = normalize_one(src, &dst, budget)?;
        let (sw, sh) = image::image_dimensions(src)
            .map_err(|e| format!("{}: {e}", src.display()))?;
        result.push(NormItem {
            index: i,
            label: label.clone(),
            src: src.clone(),
            dst,
            src_size: (sw, sh),
            dst_size: (dw, dh),
            resized,
        });
    }

    // entries out: explicit, or implied when an entries file went in
    let entries_path = match entries_out {
        Some(p) => Some(p.to_path_buf()),
        None if saw_entries => Some(out.join("entries.json")),
        None => None,
    };
    let mut entries_written = None;
    if let Some(p) = &entries_path {
        // group by label, first-appearance order
        let mut labels: Vec<String> = Vec::new();
        let mut grouped: Vec<Vec<PathBuf>> = Vec::new();
        for item in &result {
            match labels.iter().position(|l| *l == item.label) {
                Some(pos) => grouped[pos].push(item.dst.clone()),
                None => {
                    labels.push(item.label.clone());
                    grouped.push(vec![item.dst.clone()]);
                }
            }
        }
        let entries = serde_json::json!({
            "candidates": labels.iter().zip(grouped.iter()).map(|(l, imgs)| serde_json::json!({
                "label": l,
                "images": imgs.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        });
        crate::write_json(p, &entries)?;
        entries_written = Some(p.clone());
    }

    Ok(NormalizeOut {
        items: result,
        entries_written,
    })
}