use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, SampleFormat, Stream, StreamConfig as CpalStreamConfig};
use ringbuf::traits::{Consumer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use serde::{Deserialize, Serialize};

use crate::error::RelayError;
use crate::meter::AtomicMeter;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioDirection {
    Input,
    Output,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDeviceInfo {
    pub index: usize,
    pub name: String,
    pub direction: AudioDirection,
    pub is_default: bool,
    pub default_sample_rate: u32,
    pub channels: u16,
    /// On Windows WASAPI, output devices can be captured directly via loopback.
    pub supports_loopback: bool,
}

pub fn list_devices() -> Result<Vec<AudioDeviceInfo>, RelayError> {
    let host = cpal::default_host();
    let default_in = host.default_input_device().and_then(|d| d.name().ok());
    let default_out = host.default_output_device().and_then(|d| d.name().ok());
    let mut devices = Vec::new();
    let mut index = 0usize;

    if let Ok(outputs) = host.output_devices() {
        for dev in outputs {
            let Ok(name) = dev.name() else {
                continue;
            };
            let (default_sample_rate, channels) = dev
                .default_output_config()
                .map(|c| (c.sample_rate().0, c.channels()))
                .unwrap_or((48_000, 2));
            let is_default = default_out.as_deref() == Some(name.as_str());
            devices.push(AudioDeviceInfo {
                index,
                name,
                direction: AudioDirection::Output,
                is_default,
                default_sample_rate,
                channels,
                supports_loopback: cfg!(target_os = "windows"),
            });
            index += 1;
        }
    }

    if let Ok(inputs) = host.input_devices() {
        for dev in inputs {
            let Ok(name) = dev.name() else {
                continue;
            };
            let (default_sample_rate, channels) = dev
                .default_input_config()
                .map(|c| (c.sample_rate().0, c.channels()))
                .unwrap_or((48_000, 2));
            let is_default = default_in.as_deref() == Some(name.as_str());
            devices.push(AudioDeviceInfo {
                index,
                name,
                direction: AudioDirection::Input,
                is_default,
                default_sample_rate,
                channels,
                supports_loopback: false,
            });
            index += 1;
        }
    }

    Ok(devices)
}

pub struct CaptureStream {
    _stream: Stream,
    pub consumer: HeapCons<f32>,
    pub sample_rate: u32,
    pub channels: u16,
    pub device_name: String,
    pub meter: Arc<AtomicMeter>,
}

pub struct PlaybackStream {
    _stream: Stream,
    pub producer: HeapProd<f32>,
    pub sample_rate: u32,
    pub channels: u16,
    pub device_name: String,
    pub meter: Arc<AtomicMeter>,
}

fn find_output_device(query: Option<&str>) -> Result<Device, RelayError> {
    let host = cpal::default_host();
    match query {
        None => host
            .default_output_device()
            .ok_or(RelayError::NoDefaultDevice("output")),
        Some(q) => {
            let q_lower = q.to_ascii_lowercase();
            let devices = host
                .output_devices()
                .map_err(|e| RelayError::Audio(e.to_string()))?;
            for dev in devices {
                if let Ok(name) = dev.name() {
                    if name.to_ascii_lowercase().contains(&q_lower) {
                        return Ok(dev);
                    }
                }
            }
            Err(RelayError::DeviceNotFound(q.to_owned()))
        }
    }
}

fn find_input_device(query: Option<&str>) -> Result<Device, RelayError> {
    let host = cpal::default_host();
    match query {
        None => host
            .default_input_device()
            .ok_or(RelayError::NoDefaultDevice("input")),
        Some(q) => {
            let q_lower = q.to_ascii_lowercase();
            let devices = host
                .input_devices()
                .map_err(|e| RelayError::Audio(e.to_string()))?;
            for dev in devices {
                if let Ok(name) = dev.name() {
                    if name.to_ascii_lowercase().contains(&q_lower) {
                        return Ok(dev);
                    }
                }
            }
            Err(RelayError::DeviceNotFound(q.to_owned()))
        }
    }
}

/// Opens a capture stream from either a system output device (WASAPI loopback on Windows)
/// or an input device (microphone / line-in).
///
/// The audio callback performs zero heap allocations and zero mutex locks.
pub fn open_capture_stream(
    device_query: Option<&str>,
    use_microphone: bool,
    ring_capacity_samples: usize,
    muted: Arc<AtomicBool>,
) -> Result<CaptureStream, RelayError> {
    let (device, supported) = if use_microphone {
        let dev = find_input_device(device_query)?;
        let cfg = dev
            .default_input_config()
            .map_err(|e| RelayError::Audio(e.to_string()))?;
        (dev, cfg)
    } else {
        let dev = find_output_device(device_query)?;
        let cfg = dev
            .default_output_config()
            .map_err(|e| RelayError::Audio(e.to_string()))?;
        (dev, cfg)
    };

    let device_name = device
        .name()
        .unwrap_or_else(|_| "Unknown audio device".to_owned());
    let sample_format = supported.sample_format();
    let config: CpalStreamConfig = supported.into();
    let sample_rate = config.sample_rate.0;
    let channels = config.channels;

    let rb = HeapRb::<f32>::new(ring_capacity_samples.max(4096));
    let (mut prod, cons) = rb.split();
    let meter = Arc::new(AtomicMeter::new());
    let meter_cb = Arc::clone(&meter);

    let err_fn = |err| {
        eprintln!("[rustyrelay] capture stream error: {err}");
    };

    let stream = match sample_format {
        SampleFormat::F32 => device.build_input_stream(
            &config,
            move |data: &[f32], _| {
                if muted.load(Ordering::Relaxed) {
                    for _ in 0..data.len() {
                        let _ = prod.try_push(0.0);
                    }
                    meter_cb.observe(&[0.0]);
                    return;
                }
                meter_cb.observe(data);
                for &s in data {
                    let _ = prod.try_push(s);
                }
            },
            err_fn,
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            &config,
            move |data: &[i16], _| {
                let is_muted = muted.load(Ordering::Relaxed);
                let inv = 1.0f32 / (i16::MAX as f32);
                let mut peak = 0.0f32;
                for &raw in data {
                    let s = if is_muted { 0.0 } else { f32::from(raw) * inv };
                    let a = s.abs();
                    if a > peak {
                        peak = a;
                    }
                    let _ = prod.try_push(s);
                }
                meter_cb.observe(&[peak]);
            },
            err_fn,
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            &config,
            move |data: &[u16], _| {
                let is_muted = muted.load(Ordering::Relaxed);
                let mut peak = 0.0f32;
                for &raw in data {
                    let s = if is_muted {
                        0.0
                    } else {
                        (f32::from(raw) / 32768.0) - 1.0
                    };
                    let a = s.abs();
                    if a > peak {
                        peak = a;
                    }
                    let _ = prod.try_push(s);
                }
                meter_cb.observe(&[peak]);
            },
            err_fn,
            None,
        ),
        other => {
            return Err(RelayError::Audio(format!(
                "unsupported capture sample format: {other:?}"
            )));
        }
    }
    .map_err(|e| RelayError::Audio(e.to_string()))?;

    stream
        .play()
        .map_err(|e| RelayError::Audio(e.to_string()))?;

    Ok(CaptureStream {
        _stream: stream,
        consumer: cons,
        sample_rate,
        channels,
        device_name,
        meter,
    })
}

/// Opens a playback output stream backed by a lock-free SPSC ring buffer.
pub fn open_playback_stream(
    device_query: Option<&str>,
    ring_capacity_samples: usize,
) -> Result<PlaybackStream, RelayError> {
    let device = find_output_device(device_query)?;
    let supported = device
        .default_output_config()
        .map_err(|e| RelayError::Audio(e.to_string()))?;
    let device_name = device
        .name()
        .unwrap_or_else(|_| "Unknown output device".to_owned());
    let sample_format = supported.sample_format();
    let config: CpalStreamConfig = supported.into();
    let sample_rate = config.sample_rate.0;
    let channels = config.channels;

    let rb = HeapRb::<f32>::new(ring_capacity_samples.max(4096));
    let (prod, mut cons) = rb.split();
    let meter = Arc::new(AtomicMeter::new());
    let meter_cb = Arc::clone(&meter);

    let err_fn = |err| {
        eprintln!("[rustyrelay] playback stream error: {err}");
    };

    let stream = match sample_format {
        SampleFormat::F32 => device.build_output_stream(
            &config,
            move |out: &mut [f32], _| {
                for slot in out.iter_mut() {
                    *slot = cons.try_pop().unwrap_or(0.0);
                }
                meter_cb.observe(out);
            },
            err_fn,
            None,
        ),
        SampleFormat::I16 => device.build_output_stream(
            &config,
            move |out: &mut [i16], _| {
                let mut peak = 0.0f32;
                for slot in out.iter_mut() {
                    let s = cons.try_pop().unwrap_or(0.0).clamp(-1.0, 1.0);
                    let a = s.abs();
                    if a > peak {
                        peak = a;
                    }
                    *slot = (s * i16::MAX as f32).round() as i16;
                }
                meter_cb.observe(&[peak]);
            },
            err_fn,
            None,
        ),
        SampleFormat::U16 => device.build_output_stream(
            &config,
            move |out: &mut [u16], _| {
                let mut peak = 0.0f32;
                for slot in out.iter_mut() {
                    let s = cons.try_pop().unwrap_or(0.0).clamp(-1.0, 1.0);
                    let a = s.abs();
                    if a > peak {
                        peak = a;
                    }
                    *slot = ((s + 1.0) * 32767.5).round() as u16;
                }
                meter_cb.observe(&[peak]);
            },
            err_fn,
            None,
        ),
        other => {
            return Err(RelayError::Audio(format!(
                "unsupported playback sample format: {other:?}"
            )));
        }
    }
    .map_err(|e| RelayError::Audio(e.to_string()))?;

    stream
        .play()
        .map_err(|e| RelayError::Audio(e.to_string()))?;

    Ok(PlaybackStream {
        _stream: stream,
        producer: prod,
        sample_rate,
        channels,
        device_name,
        meter,
    })
}
