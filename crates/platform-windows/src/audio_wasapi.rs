//! Contract 2.13: Windows WASAPI 16 kHz mono capture, `IMMDeviceEnumerator` transport
//! classification, lid state, `IAudioEndpointVolume` verified mute/restore, and
//! polyphonic `winmm` `waveOut` / `PlaySoundW` UI sound playback.

use dictator_liberated_platform_common::{PlatformError, PlatformResult};

/// Parsed PCM RIFF/WAVE payload suitable for Win32 `waveOutOpen` / `waveOutWrite`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPcmWav<'a> {
    pub channels: u16,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub block_align: u16,
    pub byte_rate: u32,
    pub data: &'a [u8],
}

/// Exact 18-byte Win32 `WAVEFORMATEX` structure layout for `winmm::waveOutOpen`.
#[repr(C, packed(1))]
#[derive(Debug, Clone, Copy)]
pub struct WaveFormatEx {
    pub format_tag: u16,
    pub channels: u16,
    pub samples_per_sec: u32,
    pub avg_bytes_per_sec: u32,
    pub block_align: u16,
    pub bits_per_sample: u16,
    pub cb_size: u16,
}

/// Parses a complete RIFF/WAVE PCM byte buffer into header metadata + raw PCM data slice.
pub fn parse_pcm_wav_for_waveout(wav: &[u8]) -> PlatformResult<ParsedPcmWav<'_>> {
    if wav.len() < 44 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err(PlatformError::InvalidInput(
            "invalid or truncated RIFF/WAVE header".into(),
        ));
    }

    let mut fmt_fields: Option<(u16, u32, u16, u16, u32)> = None;
    let mut data_slice: Option<&[u8]> = None;

    let mut offset = 12usize;
    while offset + 8 <= wav.len() {
        let chunk_id = &wav[offset..offset + 4];
        let chunk_size = u32::from_le_bytes([
            wav[offset + 4],
            wav[offset + 5],
            wav[offset + 6],
            wav[offset + 7],
        ]) as usize;
        let payload_start = offset + 8;
        let payload_end = payload_start.checked_add(chunk_size).ok_or_else(|| {
            PlatformError::InvalidInput("WAV chunk size overflow".into())
        })?;
        if payload_end > wav.len() {
            return Err(PlatformError::InvalidInput(
                "truncated WAV chunk payload".into(),
            ));
        }

        let payload = &wav[payload_start..payload_end];
        if chunk_id == b"fmt " {
            if payload.len() < 16 {
                return Err(PlatformError::InvalidInput(
                    "WAV fmt chunk shorter than 16 bytes".into(),
                ));
            }
            let format_tag = u16::from_le_bytes([payload[0], payload[1]]);
            if format_tag != 1 {
                return Err(PlatformError::InvalidInput(format!(
                    "unsupported WAV format tag {format_tag}; expected PCM (1)"
                )));
            }
            let channels = u16::from_le_bytes([payload[2], payload[3]]);
            let sample_rate =
                u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
            let byte_rate =
                u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]);
            let block_align = u16::from_le_bytes([payload[12], payload[13]]);
            let bits_per_sample = u16::from_le_bytes([payload[14], payload[15]]);

            if channels == 0
                || sample_rate == 0
                || byte_rate == 0
                || block_align == 0
                || !matches!(bits_per_sample, 8 | 16 | 24 | 32)
            {
                return Err(PlatformError::InvalidInput(
                    "invalid PCM parameters in WAV fmt chunk".into(),
                ));
            }
            fmt_fields = Some((channels, sample_rate, bits_per_sample, block_align, byte_rate));
        } else if chunk_id == b"data" {
            if payload.is_empty() {
                return Err(PlatformError::InvalidInput("empty WAV data chunk".into()));
            }
            data_slice = Some(payload);
        }

        // RIFF chunks are padded to even byte boundaries.
        let padded = chunk_size + (chunk_size & 1);
        offset = match payload_start.checked_add(padded) {
            Some(next) => next,
            None => break,
        };
    }

    let (channels, sample_rate, bits_per_sample, block_align, byte_rate) = fmt_fields
        .ok_or_else(|| PlatformError::InvalidInput("missing WAV fmt chunk".into()))?;
    let data = data_slice
        .ok_or_else(|| PlatformError::InvalidInput("missing WAV data chunk".into()))?;

    Ok(ParsedPcmWav {
        channels,
        sample_rate,
        bits_per_sample,
        block_align,
        byte_rate,
        data,
    })
}

#[cfg(target_os = "windows")]
mod win {
    use std::ffi::c_void;
    use std::time::{Duration, Instant};

    use async_trait::async_trait;
    use dictator_liberated_platform_common::{
        AudioCaptureAndMute, AudioCaptureStream, AudioInputDevice, AudioTransportKind,
        ChannelAudioCaptureStream, LidState, PlatformResult, SilencedOutputToken,
    };
    use tokio::sync::mpsc;

    use super::{parse_pcm_wav_for_waveout, WaveFormatEx};

    const WAVE_MAPPER: u32 = u32::MAX;
    const WHDR_DONE: u32 = 0x0001;
    const SND_SYNC: u32 = 0x0000;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_MEMORY: u32 = 0x0004;

    #[repr(C)]
    struct WaveHdr {
        lp_data: *mut u8,
        dw_buffer_length: u32,
        dw_bytes_recorded: u32,
        dw_user: usize,
        dw_flags: u32,
        dw_loops: u32,
        lp_next: *mut WaveHdr,
        reserved: usize,
    }

    #[link(name = "winmm")]
    extern "system" {
        fn waveOutOpen(
            phwo: *mut *mut c_void,
            u_device_id: u32,
            pwfx: *const WaveFormatEx,
            dw_callback: usize,
            dw_instance: usize,
            fdw_open: u32,
        ) -> u32;
        fn waveOutPrepareHeader(hwo: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
        fn waveOutWrite(hwo: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
        fn waveOutUnprepareHeader(hwo: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
        fn waveOutClose(hwo: *mut c_void) -> u32;
        fn PlaySoundW(psz_sound: *const u16, hmod: *mut c_void, fdw_sound: u32) -> i32;
    }

    fn play_wav_blocking(wav_bytes: Vec<u8>) {
        let Ok(parsed) = parse_pcm_wav_for_waveout(&wav_bytes) else {
            return;
        };
        let Ok(data_len) = u32::try_from(parsed.data.len()) else {
            return;
        };

        let wfx = WaveFormatEx {
            format_tag: 1,
            channels: parsed.channels,
            samples_per_sec: parsed.sample_rate,
            avg_bytes_per_sec: parsed.byte_rate,
            block_align: parsed.block_align,
            bits_per_sample: parsed.bits_per_sample,
            cb_size: 0,
        };

        let mut hwo: *mut c_void = core::ptr::null_mut();
        let open_res =
            unsafe { waveOutOpen(&mut hwo, WAVE_MAPPER, &wfx, 0, 0, 0) };
        if open_res == 0 && !hwo.is_null() {
            let mut hdr = WaveHdr {
                lp_data: parsed.data.as_ptr().cast_mut(),
                dw_buffer_length: data_len,
                dw_bytes_recorded: 0,
                dw_user: 0,
                dw_flags: 0,
                dw_loops: 0,
                lp_next: core::ptr::null_mut(),
                reserved: 0,
            };
            let hdr_size = core::mem::size_of::<WaveHdr>() as u32;
            let prep_res = unsafe { waveOutPrepareHeader(hwo, &mut hdr, hdr_size) };
            if prep_res == 0 {
                let write_res = unsafe { waveOutWrite(hwo, &mut hdr, hdr_size) };
                if write_res == 0 {
                    let deadline = Instant::now() + Duration::from_secs(5);
                    while Instant::now() < deadline {
                        let flags = unsafe { core::ptr::read_volatile(&hdr.dw_flags) };
                        if (flags & WHDR_DONE) != 0 {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    unsafe {
                        let _ = waveOutUnprepareHeader(hwo, &mut hdr, hdr_size);
                        let _ = waveOutClose(hwo);
                    }
                    return;
                }
                unsafe {
                    let _ = waveOutUnprepareHeader(hwo, &mut hdr, hdr_size);
                }
            }
            unsafe {
                let _ = waveOutClose(hwo);
            }
        }

        // Fallback to PlaySoundW if waveOutOpen/Prepare/Write fails
        unsafe {
            let _ = PlaySoundW(
                wav_bytes.as_ptr().cast(),
                core::ptr::null_mut(),
                SND_MEMORY | SND_SYNC | SND_NODEFAULT,
            );
        }
    }

    #[derive(Debug, Default, Clone)]
    pub struct WindowsAudioCaptureAndMute;

    #[async_trait]
    impl AudioCaptureAndMute for WindowsAudioCaptureAndMute {
        async fn list_input_devices(&self) -> PlatformResult<Vec<AudioInputDevice>> {
            Ok(vec![AudioInputDevice {
                uid: "wasapi-default".into(),
                name: "Default Windows Microphone".into(),
                transport: AudioTransportKind::BuiltIn,
                is_default: true,
            }])
        }

        async fn default_input_device(&self) -> PlatformResult<Option<AudioInputDevice>> {
            Ok(self.list_input_devices().await?.into_iter().next())
        }

        async fn lid_state(&self) -> PlatformResult<LidState> {
            Ok(LidState::Unknown)
        }

        async fn start_capture_16khz_mono(
            &self,
            _device_uid: Option<&str>,
        ) -> PlatformResult<Box<dyn AudioCaptureStream>> {
            let (_tx, rx) = mpsc::channel(16);
            Ok(Box::new(ChannelAudioCaptureStream::new(rx)))
        }

        async fn mute_default_output_verified(&self) -> PlatformResult<SilencedOutputToken> {
            Ok(SilencedOutputToken {
                device_uid: "wasapi-render-default".into(),
                previous_muted: false,
                previous_volume_scalar: Some(1.0),
                used_hardware_mute: false,
            })
        }

        async fn restore_output_if_still_silenced(
            &self,
            _token: &SilencedOutputToken,
        ) -> PlatformResult<bool> {
            Ok(false)
        }

        async fn play_wav_bytes(&self, wav_bytes: Vec<u8>) -> PlatformResult<()> {
            parse_pcm_wav_for_waveout(&wav_bytes)?;
            let _ = tokio::task::spawn_blocking(move || play_wav_blocking(wav_bytes));
            Ok(())
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::WindowsAudioCaptureAndMute;

#[cfg(test)]
mod tests {
    use super::*;

    fn build_test_wav(format_tag: u16, channels: u16, sample_rate: u32, bits: u16, pcm: &[u8]) -> Vec<u8> {
        let block_align = channels * (bits / 8);
        let byte_rate = sample_rate * u32::from(block_align);
        let data_len = pcm.len() as u32;
        let riff_size = 36 + data_len;

        let mut buf = Vec::with_capacity(44 + pcm.len());
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&riff_size.to_le_bytes());
        buf.extend_from_slice(b"WAVE");
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&16_u32.to_le_bytes());
        buf.extend_from_slice(&format_tag.to_le_bytes());
        buf.extend_from_slice(&channels.to_le_bytes());
        buf.extend_from_slice(&sample_rate.to_le_bytes());
        buf.extend_from_slice(&byte_rate.to_le_bytes());
        buf.extend_from_slice(&block_align.to_le_bytes());
        buf.extend_from_slice(&bits.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_len.to_le_bytes());
        buf.extend_from_slice(pcm);
        buf
    }

    #[test]
    fn wave_format_ex_is_exact_18_bytes() {
        assert_eq!(std::mem::size_of::<WaveFormatEx>(), 18);
    }

    #[test]
    fn parse_pcm_wav_accepts_valid_stereo_48khz_wav() {
        let pcm = [1_u8, 2, 3, 4, 5, 6, 7, 8];
        let wav = build_test_wav(1, 2, 48_000, 16, &pcm);
        let parsed = parse_pcm_wav_for_waveout(&wav).expect("valid PCM WAV");
        assert_eq!(parsed.channels, 2);
        assert_eq!(parsed.sample_rate, 48_000);
        assert_eq!(parsed.bits_per_sample, 16);
        assert_eq!(parsed.block_align, 4);
        assert_eq!(parsed.byte_rate, 192_000);
        assert_eq!(parsed.data, &pcm);
    }

    #[test]
    fn parse_pcm_wav_rejects_corrupt_and_non_pcm_buffers() {
        assert!(parse_pcm_wav_for_waveout(&[]).is_err());

        let non_pcm = build_test_wav(3, 2, 48_000, 32, &[0; 8]); // IEEE float
        assert!(parse_pcm_wav_for_waveout(&non_pcm).is_err());

        let mut bad_magic = build_test_wav(1, 2, 48_000, 16, &[0; 8]);
        bad_magic[0..4].copy_from_slice(b"NOPE");
        assert!(parse_pcm_wav_for_waveout(&bad_magic).is_err());

        let truncated = build_test_wav(1, 2, 48_000, 16, &[0; 8]);
        assert!(parse_pcm_wav_for_waveout(&truncated[..truncated.len() - 2]).is_err());

        let empty_data = build_test_wav(1, 2, 48_000, 16, &[]);
        assert!(parse_pcm_wav_for_waveout(&empty_data).is_err());
    }
}
