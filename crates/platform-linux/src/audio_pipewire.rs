//! Contract 2.13: Linux PipeWire/PulseAudio/ALSA 16 kHz mono `f32` PCM audio capture,
//! `rubato` resampling, Bluetooth/USB/BuiltIn/Virtual transport classification,
//! `/proc/acpi/button/lid` state, and verified output mute/restore.

use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use rubato::{FftFixedIn, Resampler};
use dictator_liberated_platform_common::{
    AudioCaptureAndMute, AudioCaptureStream, AudioInputDevice, AudioTransportKind,
    ChannelAudioCaptureStream, LidState, PlatformError, PlatformResult, SilencedOutputToken,
};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::sync::mpsc;

pub const TARGET_SAMPLE_RATE: usize = 16_000;

static WAV_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Validates that `wav_bytes` starts with a minimal RIFF/WAVE header (`>= 44` bytes).
pub fn validate_wav_header(wav_bytes: &[u8]) -> PlatformResult<()> {
    if wav_bytes.len() < 44 || &wav_bytes[0..4] != b"RIFF" || &wav_bytes[8..12] != b"WAVE" {
        return Err(PlatformError::InvalidInput(
            "invalid RIFF/WAVE audio buffer".into(),
        ));
    }
    Ok(())
}

/// Classifies an audio input device's physical transport from name/description/bus metadata.
#[must_use]
pub fn classify_audio_transport(uid: &str, name: &str, props: &str) -> AudioTransportKind {
    let hay = format!("{uid} {name} {props}").to_ascii_lowercase();
    if hay.contains("bluez") || hay.contains("bluetooth") || hay.contains("airpods") {
        AudioTransportKind::Bluetooth
    } else if hay.contains("usb") || hay.contains("usb-audio") {
        AudioTransportKind::Usb
    } else if hay.contains("monitor")
        || hay.contains("virtual")
        || hay.contains("null")
        || hay.contains("loopback")
    {
        AudioTransportKind::Virtual
    } else if hay.contains("pci")
        || hay.contains("internal")
        || hay.contains("built-in")
        || hay.contains("analog-stereo")
        || hay.contains("digital-mic")
        || hay.contains("dmic")
    {
        AudioTransportKind::BuiltIn
    } else {
        AudioTransportKind::Other
    }
}

/// Parses `/proc/acpi/button/lid/*/state` file contents into `LidState`.
#[must_use]
pub fn parse_lid_state_text(content: &str) -> LidState {
    let lower = content.to_ascii_lowercase();
    if lower.contains("closed") {
        LidState::Closed
    } else if lower.contains("open") {
        LidState::Open
    } else {
        LidState::Unknown
    }
}

/// Downmixes multi-channel interleaved `f32` samples to mono and resamples from `src_rate` to 16 kHz via `rubato`.
pub fn resample_to_16khz_mono(
    interleaved: &[f32],
    src_rate: usize,
    channels: usize,
) -> PlatformResult<Vec<f32>> {
    if channels == 0 || src_rate == 0 {
        return Err(PlatformError::InvalidInput(
            "audio channels and sample rate must be > 0".into(),
        ));
    }
    if interleaved.is_empty() {
        return Ok(Vec::new());
    }
    let frames = interleaved.len() / channels;
    let mut mono = Vec::with_capacity(frames);
    for frame in interleaved.chunks_exact(channels) {
        let sum: f32 = frame.iter().copied().sum();
        mono.push(sum / (channels as f32));
    }
    if src_rate == TARGET_SAMPLE_RATE {
        return Ok(mono);
    }

    let chunk_size = mono.len().clamp(64, 1024);
    let mut resampler = FftFixedIn::<f32>::new(src_rate, TARGET_SAMPLE_RATE, chunk_size, 2, 1)
        .map_err(|e| PlatformError::Other(format!("rubato resampler init failed: {e}")))?;

    let mut out = Vec::new();
    let mut idx = 0usize;
    while idx < mono.len() {
        let end = (idx + chunk_size).min(mono.len());
        let mut block = mono[idx..end].to_vec();
        if block.len() < chunk_size {
            block.resize(chunk_size, 0.0);
        }
        let resampled = resampler
            .process(&[block], None)
            .map_err(|e| PlatformError::Other(format!("rubato process failed: {e}")))?;
        if let Some(ch0) = resampled.into_iter().next() {
            out.extend(ch0);
        }
        idx += chunk_size;
    }
    let expected_len =
        ((mono.len() as f64) * (TARGET_SAMPLE_RATE as f64) / (src_rate as f64)).round() as usize;
    if out.len() > expected_len && expected_len > 0 {
        out.truncate(expected_len);
    }
    Ok(out)
}

#[derive(Debug, Default, Clone)]
pub struct LinuxAudioCaptureAndMute;

impl LinuxAudioCaptureAndMute {
    /// Checks whether a device UID is a logical sentinel (`""`, `"default"`, `"auto"`, `"auto-builtin"`)
    /// rather than a real PipeWire/PulseAudio target/source name.
    #[must_use]
    pub fn is_sentinel_device_uid(uid: &str) -> bool {
        let trimmed = uid.trim();
        trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("default")
            || trimmed.eq_ignore_ascii_case("auto")
            || trimmed.eq_ignore_ascii_case("auto-builtin")
    }

    #[must_use]
    pub fn build_pw_record_args(device_uid: Option<&str>) -> Vec<String> {
        let mut args = vec![
            "--raw".to_string(),
            "--rate".to_string(),
            "16000".to_string(),
            "--channels".to_string(),
            "1".to_string(),
            "--format".to_string(),
            "f32".to_string(),
            "--latency".to_string(),
            "32ms".to_string(),
        ];
        if let Some(uid) = device_uid {
            let trimmed = uid.trim();
            if !Self::is_sentinel_device_uid(trimmed) {
                args.push("--target".to_string());
                args.push(trimmed.to_string());
            }
        }
        // Positional output target MUST come AFTER all flags!
        args.push("-".to_string());
        args
    }

    #[must_use]
    pub fn build_parecord_args(device_uid: Option<&str>) -> Vec<String> {
        let mut args = vec![
            "--raw".to_string(),
            "--rate=16000".to_string(),
            "--channels=1".to_string(),
            "--format=float32le".to_string(),
            "--latency-msec=30".to_string(),
        ];
        if let Some(uid) = device_uid {
            let trimmed = uid.trim();
            if !Self::is_sentinel_device_uid(trimmed) {
                args.push("--device".to_string());
                args.push(trimmed.to_string());
            }
        }
        args
    }

    /// Decodes complete 4-byte little-endian `f32` PCM samples from `carry`, retaining any partial
    /// trailing bytes in `carry` for the next read and replacing non-finite samples with `0.0`.
    pub fn drain_f32le_carry(carry: &mut Vec<u8>) -> Vec<f32> {
        let full = carry.len() - (carry.len() % 4);
        if full == 0 {
            return Vec::new();
        }
        let mut samples = Vec::with_capacity(full / 4);
        for chunk in carry[..full].as_chunks::<4>().0 {
            let v = f32::from_le_bytes(*chunk);
            samples.push(if v.is_finite() { v } else { 0.0 });
        }
        carry.drain(..full);
        samples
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

    /// Parses `pactl -f json list sources` output into `AudioInputDevice` items.
    #[must_use]
    pub fn parse_pactl_json_sources(
        json_str: &str,
        default_source_name: Option<&str>,
    ) -> Vec<AudioInputDevice> {
        let Ok(val) = serde_json::from_str::<serde_json::Value>(json_str) else {
            return Vec::new();
        };
        let Some(arr) = val.as_array() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for item in arr {
            let uid = item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if uid.is_empty() {
                continue;
            }
            let desc = item
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or(&uid)
                .to_string();
            let props = item
                .get("properties")
                .map(|p| p.to_string())
                .unwrap_or_default();
            let transport = classify_audio_transport(&uid, &desc, &props);
            let is_default = default_source_name.is_some_and(|d| d == uid);
            out.push(AudioInputDevice {
                uid,
                name: desc,
                transport,
                is_default,
            });
        }
        out
    }

    /// Builds player CLI arguments for a given Linux audio playback backend.
    #[must_use]
    pub fn build_wav_player_args(player_name: &str, wav_path: &Path) -> Vec<String> {
        let path_str = wav_path.to_string_lossy().into_owned();
        match player_name {
            "paplay" => vec![
                "--property=media.role=event".to_string(),
                "--client-name=Dictator".to_string(),
                path_str,
            ],
            "aplay" => vec!["-q".to_string(), path_str],
            _ => vec![path_str],
        }
    }

    fn select_wav_player() -> PlatformResult<(PathBuf, &'static str)> {
        for name in ["pw-play", "paplay", "aplay"] {
            if let Some(bin) = Self::find_in_path(name) {
                return Ok((bin, name));
            }
        }
        Err(PlatformError::UnsupportedOnPlatform(
            "no Linux WAV player found in PATH (tried pw-play, paplay, aplay)".into(),
        ))
    }

    /// Prefers RAM-backed `/dev/shm` over disk-backed temp dirs (e.g., encrypted `eCryptfs` home)
    /// when staging ephemeral WAV audio files.
    #[must_use]
    pub fn preferred_wav_temp_dir() -> PathBuf {
        let shm = Path::new("/dev/shm");
        if shm.is_dir() {
            return shm.to_path_buf();
        }
        std::env::temp_dir()
    }

    fn write_temp_wav_file(wav_bytes: &[u8]) -> PlatformResult<PathBuf> {
        let pid = std::process::id();
        let seq = WAV_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let filename = format!("dictator-sfx-{pid}-{seq}.wav");
        let primary_dir = Self::preferred_wav_temp_dir();
        let fallback_dir = std::env::temp_dir();

        let try_write = |dir: &Path| -> std::io::Result<PathBuf> {
            let path = dir.join(&filename);
            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&path)?;
            if let Err(err) = file.write_all(wav_bytes).and_then(|()| file.flush()) {
                drop(file);
                let _ = std::fs::remove_file(&path);
                return Err(err);
            }
            Ok(path)
        };

        match try_write(&primary_dir) {
            Ok(path) => Ok(path),
            Err(_) if primary_dir != fallback_dir => Ok(try_write(&fallback_dir)?),
            Err(err) => Err(PlatformError::Io(err)),
        }
    }

    async fn run_wav_player_and_cleanup(
        bin: PathBuf,
        args: Vec<String>,
        temp_path: PathBuf,
    ) -> PlatformResult<()> {
        let _guard = TempFileGuard(temp_path);
        let mut child = Command::new(&bin)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;

        match tokio::time::timeout(Duration::from_secs(5), child.wait()).await {
            Ok(Ok(status)) if status.success() => Ok(()),
            Ok(Ok(status)) => Err(PlatformError::Other(format!(
                "WAV player {} exited with status {status}",
                bin.display()
            ))),
            Ok(Err(err)) => Err(PlatformError::Io(err)),
            Err(_) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                Err(PlatformError::Timeout(5_000))
            }
        }
    }

    /// Plays a RIFF WAV byte buffer and awaits completion (useful for live verification tests).
    pub async fn play_wav_bytes_and_wait(&self, wav_bytes: Vec<u8>) -> PlatformResult<()> {
        validate_wav_header(&wav_bytes)?;
        let (bin, player_name) = Self::select_wav_player()?;
        let temp_path = Self::write_temp_wav_file(&wav_bytes)?;
        let args = Self::build_wav_player_args(player_name, &temp_path);
        Self::run_wav_player_and_cleanup(bin, args, temp_path).await
    }

    async fn query_wpctl_default_sink_volume() -> Option<(f32, bool)> {
        let wpctl = Self::find_in_path("wpctl")?;
        let out = Command::new(wpctl)
            .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .await
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let muted = text.contains("[MUTED]");
        let scalar = text
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(1.0);
        Some((scalar, muted))
    }

    async fn query_pactl_default_sink_muted() -> Option<bool> {
        let pactl = Self::find_in_path("pactl")?;
        let out = Command::new(pactl)
            .args(["get-sink-mute", "@DEFAULT_SINK@"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .await
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
        if text.contains("yes") {
            Some(true)
        } else if text.contains("no") {
            Some(false)
        } else {
            None
        }
    }
}

struct SubprocessAudioStream {
    inner: Option<ChannelAudioCaptureStream>,
    child: Arc<tokio::sync::Mutex<Option<Child>>>,
}

impl Drop for SubprocessAudioStream {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.child.try_lock() {
            if let Some(mut child) = guard.take() {
                let _ = child.start_kill();
                let _ = child.try_wait();
            }
        }
    }
}

#[async_trait]
impl AudioCaptureStream for SubprocessAudioStream {
    async fn next_chunk(&mut self) -> Option<Vec<f32>> {
        match self.inner.as_mut() {
            Some(inner) => inner.next_chunk().await,
            None => None,
        }
    }

    async fn stop(mut self: Box<Self>) -> PlatformResult<()> {
        if let Some(mut child) = self.child.lock().await.take() {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        if let Some(inner) = self.inner.take() {
            Box::new(inner).stop().await
        } else {
            Ok(())
        }
    }
}

#[async_trait]
impl AudioCaptureAndMute for LinuxAudioCaptureAndMute {
    async fn list_input_devices(&self) -> PlatformResult<Vec<AudioInputDevice>> {
        if let Some(pactl) = Self::find_in_path("pactl") {
            let default_name = tokio::process::Command::new(&pactl)
                .args(["get-default-source"])
                .output()
                .await
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
            if let Ok(out) = tokio::process::Command::new(&pactl)
                .args(["-f", "json", "list", "sources"])
                .output()
                .await
            {
                if out.status.success() {
                    let devices = Self::parse_pactl_json_sources(
                        &String::from_utf8_lossy(&out.stdout),
                        default_name.as_deref(),
                    );
                    if !devices.is_empty() {
                        return Ok(devices);
                    }
                }
            }
        }
        Ok(Vec::new())
    }

    async fn default_input_device(&self) -> PlatformResult<Option<AudioInputDevice>> {
        let devices = self.list_input_devices().await?;
        Ok(devices
            .iter()
            .find(|d| d.is_default)
            .cloned()
            .or_else(|| devices.into_iter().next()))
    }

    async fn lid_state(&self) -> PlatformResult<LidState> {
        let Ok(mut rd) = tokio::fs::read_dir("/proc/acpi/button/lid").await else {
            return Ok(LidState::Unknown);
        };
        while let Ok(Some(entry)) = rd.next_entry().await {
            let state_path = entry.path().join("state");
            if let Ok(content) = tokio::fs::read_to_string(&state_path).await {
                return Ok(parse_lid_state_text(&content));
            }
        }
        Ok(LidState::Unknown)
    }

    async fn start_capture_16khz_mono(
        &self,
        device_uid: Option<&str>,
    ) -> PlatformResult<Box<dyn AudioCaptureStream>> {
        let spawn_backend = |bin: PathBuf,
                             args: Vec<String>|
         -> PlatformResult<(Child, tokio::process::ChildStdout)> {
            let mut cmd = Command::new(bin);
            cmd.args(&args);
            let mut child = cmd
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()?;
            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| PlatformError::Other("missing audio stdout".into()))?;
            Ok((child, stdout))
        };

        let mut initial_carry = Vec::new();
        let spawn_parecord_with_fallback = |parecord: PathBuf,
                                            dev_uid: Option<&str>| {
            let mut target_uid = dev_uid.map(str::to_string);
            async move {
                let pa_args = Self::build_parecord_args(target_uid.as_deref());
                let (mut pa_child, mut pa_stdout) = spawn_backend(parecord.clone(), pa_args)?;
                let has_explicit = target_uid
                    .as_deref()
                    .is_some_and(|u| !Self::is_sentinel_device_uid(u));
                if !has_explicit {
                    return Ok::<_, PlatformError>((pa_child, pa_stdout, Vec::new()));
                }
                let mut probe_buf = [0_u8; 4096];
                let probe_res = tokio::time::timeout(
                    std::time::Duration::from_millis(150),
                    pa_stdout.read(&mut probe_buf),
                )
                .await;
                match probe_res {
                    Ok(Ok(n)) if n > 0 => Ok((pa_child, pa_stdout, probe_buf[..n].to_vec())),
                    Err(_) if matches!(pa_child.try_wait(), Ok(None)) => {
                        Ok((pa_child, pa_stdout, Vec::new()))
                    }
                    _ => {
                        let _ = pa_child.kill().await;
                        let _ = pa_child.wait().await;
                        target_uid = None;
                        let fallback_args = Self::build_parecord_args(target_uid.as_deref());
                        let (fb_child, fb_stdout) = spawn_backend(parecord, fallback_args)?;
                        Ok((fb_child, fb_stdout, Vec::new()))
                    }
                }
            }
        };

        let (child, stdout) = if let Some(pw) = Self::find_in_path("pw-record") {
            let pw_args = Self::build_pw_record_args(device_uid);
            let (mut pw_child, mut pw_stdout) = spawn_backend(pw, pw_args)?;
            let mut probe_buf = [0_u8; 4096];
            let probe_res = tokio::time::timeout(
                std::time::Duration::from_millis(200),
                pw_stdout.read(&mut probe_buf),
            )
            .await;

            let use_pw = match probe_res {
                Ok(Ok(n)) if n > 0 => {
                    initial_carry.extend_from_slice(&probe_buf[..n]);
                    true
                }
                Ok(Ok(_)) | Ok(Err(_)) => false,
                Err(_) => matches!(pw_child.try_wait(), Ok(None)),
            };

            if use_pw {
                (pw_child, pw_stdout)
            } else {
                let _ = pw_child.kill().await;
                let _ = pw_child.wait().await;
                if let Some(parecord) = Self::find_in_path("parecord") {
                    let (pa_child, pa_stdout, pa_carry) =
                        spawn_parecord_with_fallback(parecord, device_uid).await?;
                    initial_carry.extend_from_slice(&pa_carry);
                    (pa_child, pa_stdout)
                } else {
                    return Err(PlatformError::Other(
                        "pw-record exited with 0 bytes and parecord is unavailable".into(),
                    ));
                }
            }
        } else if let Some(parecord) = Self::find_in_path("parecord") {
            let (pa_child, pa_stdout, pa_carry) =
                spawn_parecord_with_fallback(parecord, device_uid).await?;
            initial_carry.extend_from_slice(&pa_carry);
            (pa_child, pa_stdout)
        } else {
            return Err(PlatformError::UnsupportedOnPlatform(
                "neither pw-record nor parecord found in PATH".into(),
            ));
        };

        let (tx, rx) = mpsc::channel::<Vec<f32>>(32);
        let child_arc = Arc::new(tokio::sync::Mutex::new(Some(child)));
        let child_for_task = Arc::clone(&child_arc);
        let mut stdout = stdout;

        tokio::spawn(async move {
            let mut carry = initial_carry;
            let mut receiver_closed = false;
            if !carry.is_empty() {
                let first_samples = Self::drain_f32le_carry(&mut carry);
                if !first_samples.is_empty() && tx.send(first_samples).await.is_err() {
                    receiver_closed = true;
                }
            }
            if !receiver_closed {
                let mut buf = vec![0_u8; 4096];
                while let Ok(n) = stdout.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    carry.extend_from_slice(&buf[..n]);
                    let samples = Self::drain_f32le_carry(&mut carry);
                    if !samples.is_empty() && tx.send(samples).await.is_err() {
                        break;
                    }
                }
            }
            if let Some(mut child) = child_for_task.lock().await.take() {
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
        });

        Ok(Box::new(SubprocessAudioStream {
            inner: Some(ChannelAudioCaptureStream::new(rx)),
            child: child_arc,
        }))
    }

    async fn mute_default_output_verified(&self) -> PlatformResult<SilencedOutputToken> {
        let (prev_vol, prev_muted) = Self::query_wpctl_default_sink_volume()
            .await
            .unwrap_or((1.0, false));
        if let Some(wpctl) = Self::find_in_path("wpctl") {
            if let Ok(status) = Command::new(&wpctl)
                .args(["set-mute", "@DEFAULT_AUDIO_SINK@", "1"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await
            {
                if status.success() {
                    let (_, now_muted) = Self::query_wpctl_default_sink_volume()
                        .await
                        .unwrap_or((prev_vol, true));
                    if !now_muted {
                        return Err(PlatformError::Other(
                            "output mute verification failed".into(),
                        ));
                    }
                    return Ok(SilencedOutputToken {
                        device_uid: "@DEFAULT_AUDIO_SINK@".into(),
                        previous_muted: prev_muted,
                        previous_volume_scalar: Some(prev_vol),
                        used_hardware_mute: true,
                    });
                }
            }
        }
        if let Some(pactl) = Self::find_in_path("pactl") {
            let prev_muted_pa = Self::query_pactl_default_sink_muted()
                .await
                .unwrap_or(false);
            if let Ok(status) = Command::new(&pactl)
                .args(["set-sink-mute", "@DEFAULT_SINK@", "1"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await
            {
                if status.success() {
                    let now_muted = Self::query_pactl_default_sink_muted()
                        .await
                        .unwrap_or(true);
                    if !now_muted {
                        return Err(PlatformError::Other(
                            "output mute verification failed".into(),
                        ));
                    }
                    return Ok(SilencedOutputToken {
                        device_uid: "@DEFAULT_SINK@".into(),
                        previous_muted: prev_muted_pa,
                        previous_volume_scalar: None,
                        used_hardware_mute: true,
                    });
                }
            }
        }
        Ok(SilencedOutputToken {
            device_uid: "@DEFAULT_AUDIO_SINK@".into(),
            previous_muted: prev_muted,
            previous_volume_scalar: Some(prev_vol),
            used_hardware_mute: false,
        })
    }

    async fn restore_output_if_still_silenced(
        &self,
        token: &SilencedOutputToken,
    ) -> PlatformResult<bool> {
        if !token.used_hardware_mute {
            return Ok(false);
        }
        if token.device_uid != "@DEFAULT_SINK@" {
            if let Some((_, currently_muted)) = Self::query_wpctl_default_sink_volume().await {
                if !currently_muted {
                    return Ok(false);
                }
                if !token.previous_muted {
                    if let Some(wpctl) = Self::find_in_path("wpctl") {
                        if let Ok(status) = Command::new(wpctl)
                            .args(["set-mute", &token.device_uid, "0"])
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status()
                            .await
                        {
                            if status.success() {
                                return Ok(true);
                            }
                        }
                    }
                } else {
                    return Ok(true);
                }
            }
        }
        let Some(currently_muted) = Self::query_pactl_default_sink_muted().await else {
            return Ok(false);
        };
        if !currently_muted {
            return Ok(false);
        }
        if !token.previous_muted {
            if let Some(pactl) = Self::find_in_path("pactl") {
                let status = Command::new(pactl)
                    .args(["set-sink-mute", "@DEFAULT_SINK@", "0"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .await?;
                return Ok(status.success());
            }
            return Ok(false);
        }
        Ok(true)
    }

    async fn play_wav_bytes(&self, wav_bytes: Vec<u8>) -> PlatformResult<()> {
        validate_wav_header(&wav_bytes)?;
        let (bin, player_name) = Self::select_wav_player()?;
        let temp_path = Self::write_temp_wav_file(&wav_bytes)?;
        let args = Self::build_wav_player_args(player_name, &temp_path);
        tokio::spawn(async move {
            let _ = Self::run_wav_player_and_cleanup(bin, args, temp_path).await;
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pw_record_and_parecord_args_place_flags_before_dash_and_ignore_sentinels() {
        for sentinel in ["", "default", "auto", "auto-builtin", "AUTO"] {
            assert!(LinuxAudioCaptureAndMute::is_sentinel_device_uid(sentinel));
            let pw = LinuxAudioCaptureAndMute::build_pw_record_args(Some(sentinel));
            assert_eq!(pw.last().map(String::as_str), Some("-"));
            assert!(!pw.iter().any(|a| a == "--target"));
            assert!(pw.contains(&"--raw".to_string()));
            assert!(pw.contains(&"--latency".to_string()));

            let pa = LinuxAudioCaptureAndMute::build_parecord_args(Some(sentinel));
            assert!(!pa.iter().any(|a| a == "--device"));
        }

        let pw_real = LinuxAudioCaptureAndMute::build_pw_record_args(Some("alsa_input.usb-mic"));
        assert_eq!(pw_real.last().map(String::as_str), Some("-"));
        let target_pos = pw_real.iter().position(|a| a == "--target").unwrap();
        let dash_pos = pw_real.iter().position(|a| a == "-").unwrap();
        assert!(target_pos < dash_pos);
    }

    #[test]
    fn drain_f32le_carry_reassembles_split_frames_and_filters_nan() {
        let mut raw = Vec::new();
        raw.extend_from_slice(&0.5_f32.to_le_bytes());
        raw.extend_from_slice(&f32::NAN.to_le_bytes());
        raw.extend_from_slice(&(-0.25_f32).to_le_bytes());

        let mut carry = raw[..5].to_vec(); // 1 full + 1 partial byte
        let s1 = LinuxAudioCaptureAndMute::drain_f32le_carry(&mut carry);
        assert_eq!(s1, vec![0.5]);
        assert_eq!(carry.len(), 1);

        carry.extend_from_slice(&raw[5..]);
        let s2 = LinuxAudioCaptureAndMute::drain_f32le_carry(&mut carry);
        assert_eq!(s2, vec![0.0, -0.25]);
        assert!(carry.is_empty());
    }

    #[test]
    fn validate_wav_header_accepts_riff_wave_and_rejects_corrupt_buffers() {
        let mut valid = vec![0_u8; 44];
        valid[0..4].copy_from_slice(b"RIFF");
        valid[8..12].copy_from_slice(b"WAVE");
        assert!(validate_wav_header(&valid).is_ok());

        assert!(validate_wav_header(&[]).is_err());
        assert!(validate_wav_header(&valid[..43]).is_err());

        let mut bad_riff = valid.clone();
        bad_riff[0..4].copy_from_slice(b"OggS");
        assert!(validate_wav_header(&bad_riff).is_err());

        let mut bad_wave = valid.clone();
        bad_wave[8..12].copy_from_slice(b"AVI ");
        assert!(validate_wav_header(&bad_wave).is_err());
    }

    #[test]
    fn build_wav_player_args_formats_each_backend_correctly() {
        let p = Path::new("/tmp/dictator-sfx-1-1.wav");
        assert_eq!(
            LinuxAudioCaptureAndMute::build_wav_player_args("pw-play", p),
            vec!["/tmp/dictator-sfx-1-1.wav"]
        );
        assert_eq!(
            LinuxAudioCaptureAndMute::build_wav_player_args("paplay", p),
            vec![
                "--property=media.role=event",
                "--client-name=Dictator",
                "/tmp/dictator-sfx-1-1.wav",
            ]
        );
        assert_eq!(
            LinuxAudioCaptureAndMute::build_wav_player_args("aplay", p),
            vec!["-q", "/tmp/dictator-sfx-1-1.wav"]
        );
    }

    #[test]
    fn temp_wav_prefers_dev_shm_and_cleans_up_with_raii_guard() {
        if Path::new("/dev/shm").is_dir() {
            assert_eq!(
                LinuxAudioCaptureAndMute::preferred_wav_temp_dir(),
                PathBuf::from("/dev/shm")
            );
        }
        let mut wav = vec![0_u8; 44];
        wav[0..4].copy_from_slice(b"RIFF");
        wav[8..12].copy_from_slice(b"WAVE");
        let path = LinuxAudioCaptureAndMute::write_temp_wav_file(&wav).unwrap();
        assert!(path.is_file());
        {
            let _guard = TempFileGuard(path.clone());
        }
        assert!(!path.exists());
    }
}
