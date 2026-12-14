use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::error::PlatformResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioTransportKind {
    BuiltIn,
    Bluetooth,
    Usb,
    Virtual,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioInputDevice {
    pub uid: String,
    pub name: String,
    pub transport: AudioTransportKind,
    pub is_default: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LidState {
    Open,
    Closed,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SilencedOutputToken {
    pub device_uid: String,
    pub previous_muted: bool,
    pub previous_volume_scalar: Option<f32>,
    pub used_hardware_mute: bool,
}

#[async_trait]
pub trait AudioCaptureStream: Send + Sync {
    /// Receives mono 16 kHz `f32` PCM frames.
    async fn next_chunk(&mut self) -> Option<Vec<f32>>;
    async fn stop(self: Box<Self>) -> PlatformResult<()>;
}

/// Contract 2.13: Audio Capture, Device Routing & System Output Silencing.
#[async_trait]
pub trait AudioCaptureAndMute: Send + Sync {
    async fn list_input_devices(&self) -> PlatformResult<Vec<AudioInputDevice>>;
    async fn default_input_device(&self) -> PlatformResult<Option<AudioInputDevice>>;
    async fn lid_state(&self) -> PlatformResult<LidState>;
    async fn start_capture_16khz_mono(
        &self,
        device_uid: Option<&str>,
    ) -> PlatformResult<Box<dyn AudioCaptureStream>>;

    async fn mute_default_output_verified(&self) -> PlatformResult<SilencedOutputToken>;
    async fn restore_output_if_still_silenced(
        &self,
        token: &SilencedOutputToken,
    ) -> PlatformResult<bool>;

    /// Plays a short UI sound effect encoded as a complete RIFF WAV byte buffer.
    /// Implementations must not block the caller/UI thread.
    async fn play_wav_bytes(&self, wav_bytes: Vec<u8>) -> PlatformResult<()>;
}

pub struct ChannelAudioCaptureStream {
    rx: mpsc::Receiver<Vec<f32>>,
}

impl ChannelAudioCaptureStream {
    #[must_use]
    pub fn new(rx: mpsc::Receiver<Vec<f32>>) -> Self {
        Self { rx }
    }
}

#[async_trait]
impl AudioCaptureStream for ChannelAudioCaptureStream {
    async fn next_chunk(&mut self) -> Option<Vec<f32>> {
        self.rx.recv().await
    }

    async fn stop(mut self: Box<Self>) -> PlatformResult<()> {
        self.rx.close();
        Ok(())
    }
}
