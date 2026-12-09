use rustfft::{num_complex::Complex, Fft, FftPlanner};
use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::sync::Notify;
use windows::Win32::Media::Audio::{
    eConsole, eMultimedia, IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_LOOPBACK, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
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
const SILENCE_RMS_THRESHOLD: f32 = 0.00008;

pub fn spawn_spectrum_worker(
    app: AppHandle,
    active_flag: Arc<AtomicBool>,
    audio_active: Arc<AtomicBool>,
    reposition_notify: Arc<Notify>,
) {
    std::thread::Builder::new()
        .name("wasapi-spectrum".to_string())
        .spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            loop {
                if !active_flag.load(Ordering::Relaxed) {
                    set_audio_active(&audio_active, &reposition_notify, false);
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                if run_loopback_session(&app, &active_flag, &audio_active, &reposition_notify)
                    .is_err()
                {
                    set_audio_active(&audio_active, &reposition_notify, false);
                    std::thread::sleep(Duration::from_millis(1200));
                }
            }
            #[allow(unreachable_code)]
            CoUninitialize();
        })
        .ok();
}

fn set_audio_active(
    audio_active: &Arc<AtomicBool>,
    reposition_notify: &Arc<Notify>,
    now_active: bool,
) {
    if audio_active.swap(now_active, Ordering::Relaxed) != now_active {
        reposition_notify.notify_one();
    }
}

unsafe fn get_preferred_render_endpoint(
    enumerator: &IMMDeviceEnumerator,
) -> Result<(IMMDevice, String), String> {
    let device = enumerator
        .GetDefaultAudioEndpoint(windows::Win32::Media::Audio::eRender, eMultimedia)
        .or_else(|_| {
            enumerator.GetDefaultAudioEndpoint(windows::Win32::Media::Audio::eRender, eConsole)
        })
        .map_err(|e| e.to_string())?;
    let id = device
        .GetId()
        .ok()
        .and_then(|pwstr| {
            let s = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0 as *const _));
            s
        })
        .unwrap_or_default();
    Ok((device, id))
}

unsafe fn run_loopback_session(
    app: &AppHandle,
    active_flag: &Arc<AtomicBool>,
    audio_active: &Arc<AtomicBool>,
    reposition_notify: &Arc<Notify>,
) -> Result<(), String> {
    let enumerator: IMMDeviceEnumerator =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
    let (device, bound_device_id) = get_preferred_render_endpoint(&enumerator)?;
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

    let mut processor = SpectrumProcessor::new(sample_rate);
    let mut ring = vec![0.0f32; FFT_SIZE];
    let mut ring_pos = 0usize;
    let mut silent_frames: u32 = 0;
    let mut settled_emitted = false;
    let mut last_device_check = Instant::now();

    loop {
        // Cleanly tear down and re-acquire endpoint if hidden or user switches mode
        if !active_flag.load(Ordering::Relaxed) {
            let _ = audio_client.Stop();
            set_audio_active(audio_active, reposition_notify, false);
            return Ok(());
        }

        // Periodically detect Windows default audio output switch (speakers <-> Bluetooth/headphones)
        if last_device_check.elapsed() >= Duration::from_millis(1500) {
            last_device_check = Instant::now();
            if let Ok((_, current_id)) = get_preferred_render_endpoint(&enumerator) {
                if !bound_device_id.is_empty() && !current_id.is_empty() && current_id != bound_device_id {
                    let _ = audio_client.Stop();
                    return Ok(());
                }
            }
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
                } else {
                    decode_pcm_to_ring(data_ptr, frames, channels, bits, is_float, &mut ring, &mut ring_pos);
                }
            }

            let _ = capture.ReleaseBuffer(num_frames);
            packet_len = capture.GetNextPacketSize().map_err(|e| e.to_string())?;
        }

        if !received_samples {
            silent_frames = silent_frames.saturating_add(1);
            if silent_frames > 4 {
                if let Some(out) = processor.decay_frame() {
                    let _ = app.emit_to("capsule", "spectrum-frame", out);
                } else if !settled_emitted {
                    let _ = app.emit_to("capsule", "spectrum-frame", [0u8; BAR_COUNT]);
                    settled_emitted = true;
                }
                if silent_frames > 35 {
                    set_audio_active(audio_active, reposition_notify, false);
                }
                let sleep_ms = if silent_frames > 60 { 150 } else { 34 };
                std::thread::sleep(Duration::from_millis(sleep_ms));
                continue;
            }
        }

        let rms = (ring.iter().map(|s| s * s).sum::<f32>() / FFT_SIZE as f32).sqrt();
        if rms < SILENCE_RMS_THRESHOLD {
            silent_frames = silent_frames.saturating_add(1);
            if let Some(out) = processor.decay_frame() {
                let _ = app.emit_to("capsule", "spectrum-frame", out);
            } else if !settled_emitted {
                let _ = app.emit_to("capsule", "spectrum-frame", [0u8; BAR_COUNT]);
                settled_emitted = true;
            }
            if silent_frames > 35 {
                set_audio_active(audio_active, reposition_notify, false);
            }
            let sleep_ms = if silent_frames > 60 { 150 } else { 34 };
            std::thread::sleep(Duration::from_millis(sleep_ms));
            continue;
        } else {
            silent_frames = 0;
            settled_emitted = false;
            set_audio_active(audio_active, reposition_notify, true);
        }

        let frame_bytes = processor.compute_frame(&ring, ring_pos, rms);
        let _ = app.emit_to("capsule", "spectrum-frame", frame_bytes);
        std::thread::sleep(Duration::from_millis(32));
    }
}

unsafe fn decode_pcm_to_ring(
    data_ptr: *const u8,
    frames: usize,
    channels: usize,
    bits: u16,
    is_float: bool,
    ring: &mut [f32],
    ring_pos: &mut usize,
) {
    if is_float && bits == 32 {
        let slice = std::slice::from_raw_parts(data_ptr as *const f32, frames * channels);
        for chunk in slice.chunks_exact(channels) {
            let mono = chunk.iter().copied().sum::<f32>() / channels as f32;
            ring[*ring_pos] = mono;
            *ring_pos = (*ring_pos + 1) % FFT_SIZE;
        }
    } else if !is_float && bits == 16 {
        let slice = std::slice::from_raw_parts(data_ptr as *const i16, frames * channels);
        for chunk in slice.chunks_exact(channels) {
            let mono = chunk.iter().map(|&s| s as f32 / 32768.0).sum::<f32>() / channels as f32;
            ring[*ring_pos] = mono;
            *ring_pos = (*ring_pos + 1) % FFT_SIZE;
        }
    } else if !is_float && bits == 32 {
        let slice = std::slice::from_raw_parts(data_ptr as *const i32, frames * channels);
        for chunk in slice.chunks_exact(channels) {
            let mono =
                chunk.iter().map(|&s| s as f32 / 2_147_483_648.0).sum::<f32>() / channels as f32;
            ring[*ring_pos] = mono;
            *ring_pos = (*ring_pos + 1) % FFT_SIZE;
        }
    } else if !is_float && bits == 24 {
        let bytes_per_frame = channels * 3;
        let slice = std::slice::from_raw_parts(data_ptr, frames * bytes_per_frame);
        for frame_bytes in slice.chunks_exact(bytes_per_frame) {
            let mut sum = 0.0f32;
            for ch in frame_bytes.chunks_exact(3) {
                let raw = ((ch[2] as i8 as i32) << 16) | ((ch[1] as i32) << 8) | (ch[0] as i32);
                sum += raw as f32 / 8_388_608.0;
            }
            ring[*ring_pos] = sum / channels as f32;
            *ring_pos = (*ring_pos + 1) % FFT_SIZE;
        }
    }
}

struct SpectrumProcessor {
    fft: Arc<dyn Fft<f32>>,
    fft_buf: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    hann: Vec<f32>,
    bin_ranges: [(usize, usize); BAR_COUNT],
    smoothed: [f32; BAR_COUNT],
    agc_rms: f32,
}

impl SpectrumProcessor {
    fn new(sample_rate: f32) -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let scratch_len = fft.get_inplace_scratch_len();
        let hann: Vec<f32> = (0..FFT_SIZE)
            .map(|n| 0.5 * (1.0 - (2.0 * PI * n as f32 / (FFT_SIZE - 1) as f32).cos()))
            .collect();
        Self {
            fft,
            fft_buf: vec![Complex { re: 0.0, im: 0.0 }; FFT_SIZE],
            scratch: vec![Complex { re: 0.0, im: 0.0 }; scratch_len],
            hann,
            bin_ranges: build_log_bin_ranges(sample_rate),
            smoothed: [0.0; BAR_COUNT],
            agc_rms: 0.04,
        }
    }

    fn decay_frame(&mut self) -> Option<[u8; BAR_COUNT]> {
        let mut any_nonzero = false;
        for val in &mut self.smoothed {
            *val *= 0.65;
            if *val > 0.01 {
                any_nonzero = true;
            } else {
                *val = 0.0;
            }
        }
        if !any_nonzero {
            return None;
        }
        let mut out = [0u8; BAR_COUNT];
        for (i, v) in self.smoothed.iter().enumerate() {
            out[i] = (v * 255.0).round() as u8;
        }
        Some(out)
    }

    fn compute_frame(&mut self, ring: &[f32], ring_pos: usize, rms: f32) -> [u8; BAR_COUNT] {
        // Gentle automatic gain control so spectrum stays lively at both 10% and 100% system volume
        if rms > self.agc_rms {
            self.agc_rms = self.agc_rms * 0.85 + rms * 0.15;
        } else {
            self.agc_rms = (self.agc_rms * 0.985 + rms * 0.015).max(0.004);
        }
        let gain = (0.12 / self.agc_rms.max(0.004)).clamp(0.6, 18.0);

        for i in 0..FFT_SIZE {
            let sample = ring[(ring_pos + i) % FFT_SIZE] * gain;
            self.fft_buf[i] = Complex {
                re: sample * self.hann[i],
                im: 0.0,
            };
        }

        self.fft.process_with_scratch(&mut self.fft_buf, &mut self.scratch);

        let norm = 2.0 / (FFT_SIZE as f32).sqrt();
        let mut frame_bytes = [0u8; BAR_COUNT];

        for (bar_idx, &(start_bin, end_bin)) in self.bin_ranges.iter().enumerate() {
            let mut peak = 0.0f32;
            for bin in start_bin..=end_bin {
                let mag = self.fft_buf[bin].norm() * norm;
                if mag > peak {
                    peak = mag;
                }
            }
            let tilt = 1.0 + (bar_idx as f32) * 0.16;
            let db = 20.0 * ((peak * tilt).max(1e-5)).log10();
            let target = ((db + 46.0) / 36.0).clamp(0.0, 1.0);

            let current = self.smoothed[bar_idx];
            self.smoothed[bar_idx] = if target > current {
                current + (target - current) * 0.72
            } else {
                (current - 0.065).max(current * 0.78).max(target)
            };

            frame_bytes[bar_idx] = (self.smoothed[bar_idx].clamp(0.0, 1.0) * 255.0).round() as u8;
        }

        frame_bytes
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spectrum_stays_responsive_at_low_listening_volume() {
        let sample_rate = 44100.0f32;
        let mut proc = SpectrumProcessor::new(sample_rate);
        let freqs = [90.0f32, 240.0, 620.0, 1800.0, 4800.0];
        let mut ring = vec![0.0f32; FFT_SIZE];
        // Simulate ~10% volume audio (amp = 0.004)
        for n in 0..FFT_SIZE {
            let t = n as f32 / sample_rate;
            let s: f32 = freqs.iter().map(|&f| (2.0 * PI * f * t).sin()).sum();
            ring[n] = (s / freqs.len() as f32) * 0.004;
        }
        let rms = (ring.iter().map(|s| s * s).sum::<f32>() / FFT_SIZE as f32).sqrt();
        assert!(rms > SILENCE_RMS_THRESHOLD);

        let mut frame = [0u8; BAR_COUNT];
        for _ in 0..8 {
            frame = proc.compute_frame(&ring, 0, rms);
        }
        let active_bars = frame.iter().filter(|&&b| b >= 30).count();
        assert!(
            active_bars >= 4,
            "Expected at least 4 lively bars at low volume, got {:?}",
            frame
        );
    }

    #[test]
    fn wasapi_multimedia_endpoint_initializes_cleanly() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            {
                let enumerator: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                        .expect("MMDeviceEnumerator");
                let (device, id) =
                    get_preferred_render_endpoint(&enumerator).expect("Default render endpoint");
                assert!(!id.is_empty());
                let audio_client: IAudioClient =
                    device.Activate(CLSCTX_ALL, None).expect("Activate IAudioClient");
                let mix_ptr = audio_client.GetMixFormat().expect("GetMixFormat");
                let init_res = audio_client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK,
                    350_000,
                    0,
                    mix_ptr,
                    None,
                );
                CoTaskMemFree(Some(mix_ptr as *const _));
                assert!(init_res.is_ok(), "WASAPI loopback init failed: {:?}", init_res);
            }
            CoUninitialize();
        }
    }
}
