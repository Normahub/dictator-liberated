//! Contract 2.17b: Linux out-of-process NDJSON `--worker-media` client and pure-Rust media/AI worker.
//!
//! Enforces `<= 40 MP` / `16,384 px` image bounds, `<= 1280x1280` video frame cap, `rqrr` QR decoding,
//! quantized dominant colors, language detection (`>= 0.5` confidence floor), and runtime CLI
//! wrappers (`tesseract`, `ffmpeg`/`ffprobe`) with graceful missing-binary fallback.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use image::imageops::FilterType;
use image::ImageReader;
use dictator_liberated_platform_common::{
    HostScriptOutput, HostScriptRequest, HostScriptsAndLocalMedia, MediaWorkerRequest,
    MediaWorkerResponse, PlatformError, PlatformResult,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::host_scripts::execute_linux_host_script;

pub const MAX_IMAGE_MEGAPIXELS: u32 = 40;
pub const MAX_IMAGE_PIXELS: u64 = 40_000_000;
pub const MAX_IMAGE_DIM_PX: u32 = 16_384;
pub const MAX_VIDEO_DIM_PX: u32 = 1_280;
pub const MIN_LANGUAGE_CONFIDENCE: f32 = 0.5;

/// Unified Linux Contract 2.17 service implementing `HostScriptsAndLocalMedia`.
#[derive(Debug, Default, Clone)]
pub struct LinuxHostScriptsAndMedia {
    worker_binary: Option<PathBuf>,
}

impl LinuxHostScriptsAndMedia {
    #[must_use]
    pub fn new() -> Self {
        Self {
            worker_binary: None,
        }
    }

    #[must_use]
    pub fn with_worker_binary(worker_binary: PathBuf) -> Self {
        Self {
            worker_binary: Some(worker_binary),
        }
    }
}

fn find_in_path(bin: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Validates image dimensions against `<= 40 MP` and `<= 16,384 px` per side without full pixel decode.
pub fn validate_image_bounds(path: &Path, max_megapixels: u32) -> PlatformResult<(u32, u32)> {
    if !path.is_file() {
        return Err(PlatformError::NotFound(path.display().to_string()));
    }
    let mut header = [0u8; 24];
    let (width, height) = if std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut header))
        .is_ok()
        && &header[0..8] == b"\x89PNG\r\n\x1a\n"
        && &header[12..16] == b"IHDR"
    {
        let w = u32::from_be_bytes([header[16], header[17], header[18], header[19]]);
        let h = u32::from_be_bytes([header[20], header[21], header[22], header[23]]);
        (w, h)
    } else {
        let reader = ImageReader::open(path)
            .map_err(PlatformError::Io)?
            .with_guessed_format()
            .map_err(PlatformError::Io)?;
        reader
            .into_dimensions()
            .map_err(|e| PlatformError::InvalidInput(format!("invalid image header: {e}")))?
    };

    let effective_mp = max_megapixels.clamp(1, MAX_IMAGE_MEGAPIXELS);
    let max_pixels = u64::from(effective_mp).saturating_mul(1_000_000);
    let pixels = u64::from(width).saturating_mul(u64::from(height));

    if width == 0 || height == 0 {
        return Err(PlatformError::InvalidInput(
            "image has zero dimension".into(),
        ));
    }
    if width > MAX_IMAGE_DIM_PX || height > MAX_IMAGE_DIM_PX {
        return Err(PlatformError::ResourceLimit(format!(
            "image dimensions {width}x{height} exceed {MAX_IMAGE_DIM_PX}px side limit"
        )));
    }
    if pixels > max_pixels || pixels > MAX_IMAGE_PIXELS {
        return Err(PlatformError::ResourceLimit(format!(
            "image pixel count {pixels} exceeds {effective_mp} MP cap"
        )));
    }
    Ok((width, height))
}

/// Pure-Rust language detection heuristic returning `None` when confidence `< 0.5`.
#[must_use]
pub fn detect_language_heuristic(text: &str) -> (Option<String>, f32) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return (None, 0.0);
    }

    let mut persian_specific = 0usize;
    let mut arabic_script = 0usize;
    let mut cyrillic = 0usize;
    let mut uk_specific = 0usize;
    let mut ru_specific = 0usize;
    let mut latin = 0usize;

    for ch in trimmed.chars() {
        if matches!(ch, 'پ' | 'چ' | 'ژ' | 'گ' | 'ک' | 'ی') {
            persian_specific += 1;
            arabic_script += 1;
        } else if ('\u{0600}'..='\u{06FF}').contains(&ch) {
            arabic_script += 1;
        } else if matches!(ch, 'і' | 'І' | 'ї' | 'Ї' | 'є' | 'Є' | 'ґ' | 'Ґ') {
            uk_specific += 1;
            cyrillic += 1;
        } else if matches!(ch, 'ы' | 'Ы' | 'э' | 'Э' | 'ё' | 'Ё' | 'ъ' | 'Ъ') {
            ru_specific += 1;
            cyrillic += 1;
        } else if ('\u{0400}'..='\u{04FF}').contains(&ch) {
            cyrillic += 1;
        } else if ch.is_ascii_alphabetic()
            || matches!(
                ch,
                'á' | 'é'
                    | 'í'
                    | 'ó'
                    | 'ú'
                    | 'ñ'
                    | 'ü'
                    | '¿'
                    | '¡'
                    | 'à'
                    | 'è'
                    | 'ì'
                    | 'ò'
                    | 'ù'
            )
        {
            latin += 1;
        }
    }

    let total_letters = arabic_script + cyrillic + latin;
    if total_letters < 3 {
        return (None, 0.25);
    }

    if arabic_script > cyrillic && arabic_script > latin {
        let conf = if persian_specific > 0 { 0.92 } else { 0.72 };
        return (Some("fa".into()), conf);
    }

    if cyrillic > latin {
        if uk_specific > ru_specific {
            return (Some("uk".into()), 0.90);
        }
        return (Some("ru".into()), if ru_specific > 0 { 0.90 } else { 0.78 });
    }

    let lower = trimmed.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return (None, 0.2);
    }

    let score =
        |markers: &[&str]| -> usize { words.iter().filter(|w| markers.contains(w)).count() };
    let es_hits = score(&[
        "el", "la", "los", "las", "de", "que", "y", "en", "para", "con", "hola",
    ]);
    let it_hits = score(&[
        "il", "lo", "la", "gli", "che", "e", "di", "per", "con", "ciao", "non",
    ]);
    let en_hits = score(&[
        "the", "and", "is", "are", "of", "to", "in", "for", "with", "hello",
    ]);

    let has_es_chars = trimmed.chars().any(|c| matches!(c, 'ñ' | '¿' | '¡' | 'á'));
    let has_it_chars = trimmed
        .chars()
        .any(|c| matches!(c, 'à' | 'è' | 'ì' | 'ò' | 'ù'));

    if es_hits > en_hits && es_hits > it_hits || (has_es_chars && es_hits >= it_hits) {
        let conf = (0.55 + (es_hits as f32) * 0.1).min(0.95);
        return (Some("es".into()), conf);
    }
    if it_hits > en_hits && it_hits > es_hits || (has_it_chars && it_hits >= es_hits) {
        let conf = (0.55 + (it_hits as f32) * 0.1).min(0.95);
        return (Some("it".into()), conf);
    }
    if en_hits > 0 || words.len() >= 2 {
        let conf = (0.52 + (en_hits as f32) * 0.1).min(0.95);
        if conf >= MIN_LANGUAGE_CONFIDENCE {
            return (Some("en".into()), conf);
        }
    }

    (None, 0.35)
}

/// Pure-Rust in-process media analysis executor (also used by `--worker-media` NDJSON server).
pub fn execute_media_request_in_process(
    req: MediaWorkerRequest,
) -> PlatformResult<MediaWorkerResponse> {
    match req {
        MediaWorkerRequest::InspectImage {
            path,
            max_megapixels,
        } => {
            let (width, height) = validate_image_bounds(&path, max_megapixels)?;
            let img = ImageReader::open(&path)
                .map_err(PlatformError::Io)?
                .with_guessed_format()
                .map_err(PlatformError::Io)?
                .decode()
                .map_err(|e| PlatformError::InvalidInput(format!("image decode failed: {e}")))?;
            let color = format!("{:?}", img.color());
            let megapixels = (f64::from(width) * f64::from(height)) / 1_000_000.0;
            Ok(MediaWorkerResponse::ImageBrief {
                width,
                height,
                caption_or_summary: format!("{width}x{height} ({megapixels:.2} MP, {color})"),
            })
        }

        MediaWorkerRequest::ExtractVideoFrames { path, max_dim } => {
            if !path.is_file() {
                return Err(PlatformError::NotFound(path.display().to_string()));
            }
            let capped_dim = max_dim.clamp(1, MAX_VIDEO_DIM_PX);
            let Some(ffmpeg_bin) = find_in_path("ffmpeg") else {
                return Err(PlatformError::UnsupportedOnPlatform(
                    "ffmpeg binary not found in PATH for video frame extraction".into(),
                ));
            };
            let mut duration_ms = 0u64;
            if let Some(ffprobe_bin) = find_in_path("ffprobe") {
                if let Ok(out) = std::process::Command::new(ffprobe_bin)
                    .args([
                        "-v",
                        "error",
                        "-show_entries",
                        "format=duration",
                        "-of",
                        "default=noprint_wrappers=1:nokey=1",
                    ])
                    .arg(&path)
                    .output()
                {
                    if let Ok(secs) = String::from_utf8_lossy(&out.stdout).trim().parse::<f64>() {
                        duration_ms = (secs * 1000.0).max(0.0) as u64;
                    }
                }
            }
            let tmp_dir = std::env::temp_dir().join(format!(
                "dictator-liberated-vframes-{}-{}",
                std::process::id(),
                uuid::Uuid::new_v4()
            ));
            std::fs::create_dir_all(&tmp_dir)?;
            let scale_filter = format!(
                "fps=1,scale='min({capped_dim},iw)':'min({capped_dim},ih)':force_original_aspect_ratio=decrease"
            );
            let out_pattern = tmp_dir.join("frame_%03d.png");
            let status = std::process::Command::new(ffmpeg_bin)
                .args(["-y", "-i"])
                .arg(&path)
                .args(["-vf", &scale_filter, "-frames:v", "8"])
                .arg(&out_pattern)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()?;

            let frame_count = std::fs::read_dir(&tmp_dir)
                .map(|rd| rd.flatten().count() as u32)
                .unwrap_or(0);
            let _ = std::fs::remove_dir_all(&tmp_dir);
            if !status.success() {
                return Err(PlatformError::Other(
                    "ffmpeg video extraction failed".into(),
                ));
            }
            Ok(MediaWorkerResponse::VideoBrief {
                duration_ms,
                frame_count,
                summary: format!("extracted {frame_count} frames capped at {capped_dim}px"),
            })
        }

        MediaWorkerRequest::OcrImage { path } => {
            let _ = validate_image_bounds(&path, MAX_IMAGE_MEGAPIXELS)?;
            let Some(tesseract_bin) = find_in_path("tesseract") else {
                return Err(PlatformError::UnsupportedOnPlatform(
                    "tesseract binary not found in PATH for OCR".into(),
                ));
            };
            let output = std::process::Command::new(tesseract_bin)
                .arg(&path)
                .arg("stdout")
                .stdin(Stdio::null())
                .stderr(Stdio::piped())
                .output()?;
            if !output.status.success() {
                return Err(PlatformError::Other(format!(
                    "tesseract OCR failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )));
            }
            Ok(MediaWorkerResponse::OcrResult {
                text: String::from_utf8_lossy(&output.stdout).trim().to_string(),
            })
        }

        MediaWorkerRequest::DetectBarcodes { path } => {
            let _ = validate_image_bounds(&path, MAX_IMAGE_MEGAPIXELS)?;
            let img = ImageReader::open(&path)
                .map_err(PlatformError::Io)?
                .with_guessed_format()
                .map_err(PlatformError::Io)?
                .decode()
                .map_err(|e| PlatformError::InvalidInput(format!("image decode failed: {e}")))?
                .to_luma8();
            let mut prepared = rqrr::PreparedImage::prepare(img);
            let grids = prepared.detect_grids();
            let mut payloads = Vec::new();
            for grid in grids {
                if let Ok((_, content)) = grid.decode() {
                    payloads.push(content);
                }
            }
            Ok(MediaWorkerResponse::BarcodeResult { payloads })
        }

        MediaWorkerRequest::DominantColors { path, count } => {
            let _ = validate_image_bounds(&path, MAX_IMAGE_MEGAPIXELS)?;
            let img = ImageReader::open(&path)
                .map_err(PlatformError::Io)?
                .with_guessed_format()
                .map_err(PlatformError::Io)?
                .decode()
                .map_err(|e| PlatformError::InvalidInput(format!("image decode failed: {e}")))?;
            let thumb = img.resize(64, 64, FilterType::Triangle).to_rgb8();

            // Quantize into 12-bit (4 bits per channel) buckets and average exact RGB values per bucket.
            let mut buckets: HashMap<u16, (u64, u64, u64, u64)> = HashMap::new();
            for px in thumb.pixels() {
                let key = ((u16::from(px[0] >> 4)) << 8)
                    | ((u16::from(px[1] >> 4)) << 4)
                    | u16::from(px[2] >> 4);
                let entry = buckets.entry(key).or_insert((0, 0, 0, 0));
                entry.0 += 1;
                entry.1 += u64::from(px[0]);
                entry.2 += u64::from(px[1]);
                entry.3 += u64::from(px[2]);
            }

            let mut ranked: Vec<(u64, u8, u8, u8)> = buckets
                .into_values()
                .map(|(n, r, g, b)| (n, (r / n) as u8, (g / n) as u8, (b / n) as u8))
                .collect();
            ranked.sort_by_key(|a| std::cmp::Reverse(a.0));

            let target = usize::from(count.clamp(1, 16));
            let hex_colors = ranked
                .into_iter()
                .take(target)
                .map(|(_, r, g, b)| format!("#{r:02X}{g:02X}{b:02X}"))
                .collect();
            Ok(MediaWorkerResponse::DominantColors { hex_colors })
        }

        MediaWorkerRequest::DetectLanguage { text } => {
            let (language, confidence) = detect_language_heuristic(&text);
            Ok(MediaWorkerResponse::LanguageDetect {
                language,
                confidence,
            })
        }
    }
}

/// Sends a single `MediaWorkerRequest` to an out-of-process `--worker-media` NDJSON subprocess.
pub async fn invoke_media_worker_ndjson(
    worker_bin: &Path,
    req: &MediaWorkerRequest,
) -> PlatformResult<MediaWorkerResponse> {
    let mut child = Command::new(worker_bin)
        .arg("--worker-media")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;

    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| PlatformError::Other("missing worker stdin".into()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| PlatformError::Other("missing worker stdout".into()))?;

    let line = serde_json::to_string(req)
        .map_err(|e| PlatformError::Other(format!("serialize MediaWorkerRequest failed: {e}")))?;
    stdin.write_all(line.as_bytes()).await?;
    stdin.write_all(b"\n").await?;
    stdin.flush().await?;
    drop(stdin);

    let mut reader = BufReader::new(stdout);
    let mut resp_line = String::new();
    tokio::time::timeout(Duration::from_secs(30), reader.read_line(&mut resp_line))
        .await
        .map_err(|_| PlatformError::Timeout(30_000))??;

    let _ = child.wait().await;
    if resp_line.trim().is_empty() {
        return Err(PlatformError::Other(
            "media worker exited without NDJSON response".into(),
        ));
    }
    serde_json::from_str::<MediaWorkerResponse>(resp_line.trim()).map_err(|e| {
        PlatformError::Other(format!("invalid NDJSON response from media worker: {e}"))
    })
}

#[async_trait]
impl HostScriptsAndLocalMedia for LinuxHostScriptsAndMedia {
    async fn execute_host_script(
        &self,
        req: HostScriptRequest,
        timeout_secs: u64,
    ) -> PlatformResult<HostScriptOutput> {
        execute_linux_host_script(req, timeout_secs).await
    }

    async fn invoke_media_worker(
        &self,
        req: MediaWorkerRequest,
    ) -> PlatformResult<MediaWorkerResponse> {
        if let Some(bin) = &self.worker_binary {
            if let Ok(resp) = invoke_media_worker_ndjson(bin, &req).await {
                return Ok(resp);
            }
        }
        tokio::task::spawn_blocking(move || execute_media_request_in_process(req))
            .await
            .map_err(|e| PlatformError::Other(format!("media worker task failed: {e}")))?
    }
}
