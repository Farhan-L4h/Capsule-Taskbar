use rustfft::{num_complex::Complex, FftPlanner};
use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};

const FFT_SIZE: usize = 1024;
const BAR_COUNT: usize = 16;
const WAVE_FORMAT_PCM_TAG: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT_TAG: u16 = 3;

pub fn spawn_spectrum_worker(app: AppHandle, active_flag: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("wasapi-spectrum".to_string())
        .spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            loop {
                if !active_flag.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                if run_loopback_session(&app, &active_flag).is_err() {
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
            #[allow(unreachable_code)]
            CoUninitialize();
        })
        .ok();
}

unsafe fn run_loopback_session(
    app: &AppHandle,
    active_flag: &Arc<AtomicBool>,
) -> Result<(), String> {
    let enumerator: IMMDeviceEnumerator =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
    let device = enumerator
        .GetDefaultAudioEndpoint(eRender, eConsole)
        .map_err(|e| e.to_string())?;
    let audio_client: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(|e| e.to_string())?;

    let mix_ptr = audio_client.GetMixFormat().map_err(|e| e.to_string())?;
    if mix_ptr.is_null() {
        return Err("Null mix format".to_string());
    }
    let wf: WAVEFORMATEX = *mix_ptr;
    let channels = wf.nChannels.max(1) as usize;
    let sample_rate = wf.nSamplesPerSec.max(8000) as f32;
    let bits = wf.wBitsPerSample;
    let is_float = is_ieee_float_format(mix_ptr);

    // 35ms buffer in 100-ns units
    let init_res = audio_client.Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_LOOPBACK,
        350_000,
        0,
        mix_ptr,
        None,
    );
    CoTaskMemFree(Some(mix_ptr as *const _));
    init_res.map_err(|e| e.to_string())?;

    let capture: IAudioCaptureClient = audio_client
        .GetService()
        .map_err(|e| e.to_string())?;
    audio_client.Start().map_err(|e| e.to_string())?;

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FFT_SIZE);
    let mut fft_buf = vec![Complex { re: 0.0f32, im: 0.0f32 }; FFT_SIZE];
    let mut scratch = vec![Complex { re: 0.0f32, im: 0.0f32 }; fft.get_inplace_scratch_len()];
    let hann: Vec<f32> = (0..FFT_SIZE)
        .map(|n| 0.5 * (1.0 - (2.0 * PI * n as f32 / (FFT_SIZE - 1) as f32).cos()))
        .collect();

    let bin_ranges = build_log_bin_ranges(sample_rate);
    let mut ring = vec![0.0f32; FFT_SIZE];
    let mut ring_pos = 0usize;
    let mut smoothed = [0.0f32; BAR_COUNT];
    let mut silent_frames: u32 = 0;
    let mut settled_emitted = false;

    loop {
        if !active_flag.load(Ordering::Relaxed) {
            let _ = audio_client.Stop();
            // Wait until Music mode becomes active again
            while !active_flag.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(180));
            }
            smoothed = [0.0; BAR_COUNT];
            silent_frames = 0;
            settled_emitted = false;
            audio_client.Start().map_err(|e| e.to_string())?;
        }

        let mut received_samples = false;
        let mut packet_len = capture.GetNextPacketSize().map_err(|e| e.to_string())?;

        while packet_len > 0 {
            let mut data_ptr = std::ptr::null_mut();
            let mut num_frames = 0u32;
            let mut flags = 0u32;
            capture
                .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                .map_err(|e| e.to_string())?;

            let is_silent_flag = (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0;
            let frames = num_frames as usize;

            if frames > 0 {
                received_samples = true;
                if is_silent_flag || data_ptr.is_null() {
                    for _ in 0..frames {
                        ring[ring_pos] = 0.0;
                        ring_pos = (ring_pos + 1) % FFT_SIZE;
                    }
                } else if is_float && bits == 32 {
                    let slice =
                        std::slice::from_raw_parts(data_ptr as *const f32, frames * channels);
                    for chunk in slice.chunks_exact(channels) {
                        let mono = chunk.iter().copied().sum::<f32>() / channels as f32;
                        ring[ring_pos] = mono;
                        ring_pos = (ring_pos + 1) % FFT_SIZE;
                    }
                } else if !is_float && bits == 16 {
                    let slice =
                        std::slice::from_raw_parts(data_ptr as *const i16, frames * channels);
                    for chunk in slice.chunks_exact(channels) {
                        let mono = chunk
                            .iter()
                            .map(|&s| s as f32 / 32768.0)
                            .sum::<f32>()
                            / channels as f32;
                        ring[ring_pos] = mono;
                        ring_pos = (ring_pos + 1) % FFT_SIZE;
                    }
                }
            }

            let _ = capture.ReleaseBuffer(num_frames);
            packet_len = capture.GetNextPacketSize().map_err(|e| e.to_string())?;
        }

        if !received_samples {
            silent_frames = silent_frames.saturating_add(1);
            if silent_frames > 4 {
                let mut any_nonzero = false;
                for val in &mut smoothed {
                    *val *= 0.65;
                    if *val > 0.01 {
                        any_nonzero = true;
                    } else {
                        *val = 0.0;
                    }
                }
                if any_nonzero {
                    let mut out = [0u8; BAR_COUNT];
                    for (i, v) in smoothed.iter().enumerate() {
                        out[i] = (v * 255.0) as u8;
                    }
                    let _ = app.emit_to("capsule", "spectrum-frame", out);
                } else if !settled_emitted {
                    let _ = app.emit_to("capsule", "spectrum-frame", [0u8; BAR_COUNT]);
                    settled_emitted = true;
                }
                // Auto-sleep when silent (> 2 seconds -> 150ms sleep, zero FFT, zero IPC)
                let sleep_ms = if silent_frames > 60 { 150 } else { 36 };
                std::thread::sleep(Duration::from_millis(sleep_ms));
                continue;
            }
        }

        // Compute RMS energy on latest 1024 samples
        let rms = (ring.iter().map(|s| s * s).sum::<f32>() / FFT_SIZE as f32).sqrt();
        if rms < 0.00035 {
            silent_frames = silent_frames.saturating_add(1);
            if silent_frames > 60 {
                if !settled_emitted {
                    smoothed = [0.0; BAR_COUNT];
                    let _ = app.emit_to("capsule", "spectrum-frame", [0u8; BAR_COUNT]);
                    settled_emitted = true;
                }
                std::thread::sleep(Duration::from_millis(150));
                continue;
            }
        } else {
            silent_frames = 0;
            settled_emitted = false;
        }

        for i in 0..FFT_SIZE {
            let sample = ring[(ring_pos + i) % FFT_SIZE];
            fft_buf[i] = Complex {
                re: sample * hann[i],
                im: 0.0,
            };
        }

        fft.process_with_scratch(&mut fft_buf, &mut scratch);

        let norm = 2.0 / (FFT_SIZE as f32).sqrt();
        let mut frame_bytes = [0u8; BAR_COUNT];

        for (bar_idx, &(start_bin, end_bin)) in bin_ranges.iter().enumerate() {
            let mut peak = 0.0f32;
            for bin in start_bin..=end_bin {
                let mag = fft_buf[bin].norm() * norm;
                if mag > peak {
                    peak = mag;
                }
            }
            // High-frequency tilt compensation so treble bars look balanced with bass
            let tilt = 1.0 + (bar_idx as f32) * 0.14;
            let db = 20.0 * ((peak * tilt).max(1e-5)).log10();
            let target = ((db + 42.0) / 38.0).clamp(0.0, 1.0);

            let current = smoothed[bar_idx];
            smoothed[bar_idx] = if target > current {
                current + (target - current) * 0.68
            } else {
                (current - 0.065).max(current * 0.78).max(target)
            };

            frame_bytes[bar_idx] = (smoothed[bar_idx].clamp(0.0, 1.0) * 255.0).round() as u8;
        }

        let _ = app.emit_to("capsule", "spectrum-frame", frame_bytes);
        std::thread::sleep(Duration::from_millis(32));
    }
}

unsafe fn is_ieee_float_format(mix_ptr: *const WAVEFORMATEX) -> bool {
    let wf = *mix_ptr;
    if wf.wFormatTag == WAVE_FORMAT_IEEE_FLOAT_TAG {
        return true;
    }
    if wf.wFormatTag == WAVE_FORMAT_PCM_TAG {
        return false;
    }
    if wf.wFormatTag == WAVE_FORMAT_EXTENSIBLE as u16
        && wf.cbSize as usize >= (std::mem::size_of::<WAVEFORMATEXTENSIBLE>() - std::mem::size_of::<WAVEFORMATEX>())
    {
        let ext = (mix_ptr as *const WAVEFORMATEXTENSIBLE).read_unaligned();
        let sub = std::ptr::addr_of!(ext.SubFormat).read_unaligned();
        return sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
    }
    false
}

fn build_log_bin_ranges(sample_rate: f32) -> [(usize, usize); BAR_COUNT] {
    let min_hz = 48.0f32;
    let max_hz = (sample_rate * 0.42).min(14_000.0);
    let nyquist_bins = FFT_SIZE / 2 - 1;
    let hz_per_bin = sample_rate / FFT_SIZE as f32;

    let mut ranges = [(1usize, 1usize); BAR_COUNT];
    let mut prev_end = 0usize;

    for i in 0..BAR_COUNT {
        let t0 = i as f32 / BAR_COUNT as f32;
        let t1 = (i + 1) as f32 / BAR_COUNT as f32;
        let f0 = min_hz * (max_hz / min_hz).powf(t0);
        let f1 = min_hz * (max_hz / min_hz).powf(t1);

        let mut b0 = ((f0 / hz_per_bin).floor() as usize).clamp(1, nyquist_bins);
        if b0 <= prev_end && prev_end < nyquist_bins {
            b0 = prev_end + 1;
        }
        let b1 = ((f1 / hz_per_bin).ceil() as usize).clamp(b0, nyquist_bins);
        prev_end = b1;
        ranges[i] = (b0, b1);
    }
    ranges
}
