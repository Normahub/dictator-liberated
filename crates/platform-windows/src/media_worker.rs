//! Contract 2.17b: Windows out-of-process media worker (`--worker-media` NDJSON) + pure-Rust image/QR/color/language analysis.

use std::collections::HashMap;
use std::path::Path;

use image::imageops::FilterType;
use image::ImageReader;
use dictator_liberated_platform_common::{
    MediaWorkerRequest, MediaWorkerResponse, PlatformError, PlatformResult,
};

pub const MAX_IMAGE_MEGAPIXELS: u32 = 40;
pub const MAX_IMAGE_DIM_PX: u32 = 16_384;
pub const MAX_VIDEO_DIM_PX: u32 = 1_280;

pub fn validate_image_bounds(path: &Path, max_megapixels: u32) -> PlatformResult<(u32, u32)> {
    if !path.is_file() {
        return Err(PlatformError::NotFound(path.display().to_string()));
    }
    let mut header = [0u8; 24];
    let (w, h) = if std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut header))
        .is_ok()
        && &header[0..8] == b"\x89PNG\r\n\x1a\n"
        && &header[12..16] == b"IHDR"
    {
        let w = u32::from_be_bytes([header[16], header[17], header[18], header[19]]);
        let h = u32::from_be_bytes([header[20], header[21], header[22], header[23]]);
        (w, h)
    } else {
        let reader = ImageReader::open(path)?.with_guessed_format()?;
        reader
            .into_dimensions()
            .map_err(|e| PlatformError::InvalidInput(format!("invalid image: {e}")))?
    };
    let cap_mp = max_megapixels.clamp(1, MAX_IMAGE_MEGAPIXELS);
    let max_px = u64::from(cap_mp).saturating_mul(1_000_000);
    let total = u64::from(w).saturating_mul(u64::from(h));
    if w == 0 || h == 0 {
        return Err(PlatformError::InvalidInput("zero image dimension".into()));
    }
    if w > MAX_IMAGE_DIM_PX || h > MAX_IMAGE_DIM_PX || total > max_px {
        return Err(PlatformError::ResourceLimit(format!(
            "image {w}x{h} exceeds bounds ({MAX_IMAGE_DIM_PX}px / {cap_mp} MP)"
        )));
    }
    Ok((w, h))
}

#[must_use]
pub fn detect_language_heuristic(text: &str) -> (Option<String>, f32) {
    let trimmed = text.trim();
    if trimmed.len() < 3 {
        return (None, 0.2);
    }
    if trimmed
        .chars()
        .any(|c| ('\u{0600}'..='\u{06FF}').contains(&c))
    {
        return (Some("fa".into()), 0.85);
    }
    if trimmed
        .chars()
        .any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))
    {
        let uk = trimmed.chars().any(|c| matches!(c, 'і' | 'ї' | 'є' | 'ґ'));
        return (Some(if uk { "uk" } else { "ru" }.into()), 0.85);
    }
    (Some("en".into()), 0.65)
}

pub fn execute_media_request_in_process(
    req: MediaWorkerRequest,
) -> PlatformResult<MediaWorkerResponse> {
    match req {
        MediaWorkerRequest::InspectImage {
            path,
            max_megapixels,
        } => {
            let (width, height) = validate_image_bounds(&path, max_megapixels)?;
            Ok(MediaWorkerResponse::ImageBrief {
                width,
                height,
                caption_or_summary: format!("{width}x{height}"),
            })
        }
        MediaWorkerRequest::ExtractVideoFrames { path, max_dim } => {
            if !path.is_file() {
                return Err(PlatformError::NotFound(path.display().to_string()));
            }
            let _capped = max_dim.clamp(1, MAX_VIDEO_DIM_PX);
            Err(PlatformError::UnsupportedOnPlatform(
                "ffmpeg video extraction unavailable".into(),
            ))
        }
        MediaWorkerRequest::OcrImage { path } => {
            let _ = validate_image_bounds(&path, MAX_IMAGE_MEGAPIXELS)?;
            Err(PlatformError::UnsupportedOnPlatform(
                "tesseract OCR unavailable".into(),
            ))
        }
        MediaWorkerRequest::DetectBarcodes { path } => {
            let _ = validate_image_bounds(&path, MAX_IMAGE_MEGAPIXELS)?;
            let img = ImageReader::open(&path)?
                .with_guessed_format()?
                .decode()
                .map_err(|e| PlatformError::InvalidInput(e.to_string()))?
                .to_luma8();
            let mut prep = rqrr::PreparedImage::prepare(img);
            let mut payloads = Vec::new();
            for grid in prep.detect_grids() {
                if let Ok((_, text)) = grid.decode() {
                    payloads.push(text);
                }
            }
            Ok(MediaWorkerResponse::BarcodeResult { payloads })
        }
        MediaWorkerRequest::DominantColors { path, count } => {
            let _ = validate_image_bounds(&path, MAX_IMAGE_MEGAPIXELS)?;
            let img = ImageReader::open(&path)?
                .with_guessed_format()?
                .decode()
                .map_err(|e| PlatformError::InvalidInput(e.to_string()))?;
            let thumb = img.resize(64, 64, FilterType::Triangle).to_rgb8();
            let mut buckets: HashMap<u16, (u64, u64, u64, u64)> = HashMap::new();
            for px in thumb.pixels() {
                let key = ((u16::from(px[0] >> 4)) << 8)
                    | ((u16::from(px[1] >> 4)) << 4)
                    | u16::from(px[2] >> 4);
                let e = buckets.entry(key).or_insert((0, 0, 0, 0));
                e.0 += 1;
                e.1 += u64::from(px[0]);
                e.2 += u64::from(px[1]);
                e.3 += u64::from(px[2]);
            }
            let mut ranked: Vec<(u64, u8, u8, u8)> = buckets
                .into_values()
                .map(|(n, r, g, b)| (n, (r / n) as u8, (g / n) as u8, (b / n) as u8))
                .collect();
            ranked.sort_by_key(|a| std::cmp::Reverse(a.0));
            let hex_colors = ranked
                .into_iter()
                .take(usize::from(count.clamp(1, 16)))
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

#[cfg(target_os = "windows")]
mod win {
    use async_trait::async_trait;
    use dictator_liberated_platform_common::{
        HostScriptOutput, HostScriptRequest, HostScriptsAndLocalMedia, MediaWorkerRequest,
        MediaWorkerResponse, PlatformError, PlatformResult,
    };

    use super::execute_media_request_in_process;
    use crate::host_scripts::execute_windows_host_script;

    #[derive(Debug, Default, Clone)]
    pub struct WindowsHostScriptsAndMedia;

    #[async_trait]
    impl HostScriptsAndLocalMedia for WindowsHostScriptsAndMedia {
        async fn execute_host_script(
            &self,
            req: HostScriptRequest,
            timeout_secs: u64,
        ) -> PlatformResult<HostScriptOutput> {
            execute_windows_host_script(req, timeout_secs).await
        }

        async fn invoke_media_worker(
            &self,
            req: MediaWorkerRequest,
        ) -> PlatformResult<MediaWorkerResponse> {
            tokio::task::spawn_blocking(move || execute_media_request_in_process(req))
                .await
                .map_err(|e| PlatformError::Other(e.to_string()))?
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::WindowsHostScriptsAndMedia;
