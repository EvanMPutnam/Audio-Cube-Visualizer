use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, Stream};
use hound::SampleFormat as HoundSampleFormat;
use realfft::RealFftPlanner;
use realfft::num_complex::Complex;
use std::error::Error;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::vis::common::{FFT_SIZE, HOP_SIZE, N_BUCKETS};

const MIN_FREQUENCY_HZ: f32 = 40.0;
const MAX_FREQUENCY_HZ: f32 = 16_000.0;
const LOG_MAGNITUDE_SCALE: f32 = 20_000.0;
const NORMALIZATION_GAMMA: f32 = 0.7;

#[derive(Debug)]
pub enum AudioError {
    Wav(hound::Error),
    NoOutputDevice,
    DefaultOutputConfig(cpal::DefaultStreamConfigError),
    BuildOutputStream(cpal::BuildStreamError),
    PlayStream(cpal::PlayStreamError),
    UnsupportedOutputSampleFormat(SampleFormat),
}

struct PlaybackState {
    position_samples: AtomicU64,
    paused: AtomicBool,
    pending_seek_samples: AtomicU64,
    seek_pending: AtomicBool,
}

#[derive(Clone, Copy)]
struct OutputStreamConfig {
    channels: usize,
    source_step: f64,
    total_samples: f64,
}

pub struct AudioPlayback {
    state: Arc<PlaybackState>,
    sample_rate: u32,
    total_samples: f64,
    _stream: Stream,
}

pub fn load_wav_mono(path: &str) -> Result<(Vec<f32>, u32), AudioError> {
    let mut reader = hound::WavReader::open(path)?;
    let spec = reader.spec();

    let channels = spec.channels.max(1) as usize;
    let sample_rate = spec.sample_rate;

    let raw_samples: Vec<f32> = match spec.sample_format {
        HoundSampleFormat::Float => reader
            .samples::<f32>()
            .map(|sample| sample.map(|value| value.clamp(-1.0, 1.0)))
            .collect::<Result<Vec<_>, _>>()?,

        HoundSampleFormat::Int => {
            let max_amplitude = 1_i64 << (spec.bits_per_sample - 1);

            reader
                .samples::<i32>()
                .map(|sample| {
                    sample.map(|value| (value as f32 / max_amplitude as f32).clamp(-1.0, 1.0))
                })
                .collect::<Result<Vec<_>, _>>()?
        }
    };

    let mut mono = Vec::with_capacity(raw_samples.len() / channels);

    for frame in raw_samples.chunks(channels) {
        let sum = frame.iter().copied().sum::<f32>();
        mono.push(sum / frame.len() as f32);
    }

    Ok((mono, sample_rate))
}

pub fn build_spectrum_frames(samples: &[f32], sample_rate: u32) -> Vec<[f32; N_BUCKETS]> {
    let mut planner = RealFftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FFT_SIZE);

    let hann_window: Vec<f32> = (0..FFT_SIZE)
        .map(|i| 0.5 - 0.5 * ((std::f32::consts::TAU * i as f32) / (FFT_SIZE - 1) as f32).cos())
        .collect();

    let mut input = fft.make_input_vec();
    let mut spectrum = fft.make_output_vec();

    let mut frames = Vec::new();
    let mut start = 0usize;

    loop {
        for (i, (input_sample, window)) in input.iter_mut().zip(hann_window.iter()).enumerate() {
            let sample = samples.get(start + i).copied().unwrap_or(0.0);
            *input_sample = sample * *window;
        }

        fft.process(&mut input, &mut spectrum)
            .expect("FFT processing failed");

        frames.push(spectrum_to_buckets(&spectrum, sample_rate));

        if start + FFT_SIZE >= samples.len() {
            break;
        }

        start += HOP_SIZE;
    }

    normalize_frames(&mut frames);

    frames
}

pub fn spectrum_to_buckets(spectrum: &[Complex<f32>], sample_rate: u32) -> [f32; N_BUCKETS] {
    let mut buckets = [0.0f32; N_BUCKETS];

    let nyquist_hz = sample_rate as f32 * 0.5;
    let min_hz = MIN_FREQUENCY_HZ;
    let max_hz = nyquist_hz.max(min_hz * 2.0).min(MAX_FREQUENCY_HZ);

    let bin_hz = sample_rate as f32 / FFT_SIZE as f32;

    for (bucket, bucket_value) in buckets.iter_mut().enumerate() {
        let t0 = bucket as f32 / N_BUCKETS as f32;
        let t1 = (bucket + 1) as f32 / N_BUCKETS as f32;

        let f0 = min_hz * (max_hz / min_hz).powf(t0);
        let f1 = min_hz * (max_hz / min_hz).powf(t1);

        let start_bin = ((f0 / bin_hz).floor() as usize).clamp(1, spectrum.len() - 1);
        let end_bin = ((f1 / bin_hz).ceil() as usize).clamp(start_bin + 1, spectrum.len());

        let count = end_bin - start_bin;
        let sum: f32 = spectrum
            .iter()
            .take(end_bin)
            .skip(start_bin)
            .map(|bin| bin.norm() / FFT_SIZE as f32)
            .sum();

        let average = if count > 0 { sum / count as f32 } else { 0.0 };

        *bucket_value = (1.0 + average * LOG_MAGNITUDE_SCALE).ln();
    }

    buckets
}

pub fn normalize_frames(frames: &mut [[f32; N_BUCKETS]]) {
    let max_value = frames
        .iter()
        .flat_map(|frame| frame.iter())
        .copied()
        .fold(0.0f32, f32::max);

    if max_value <= f32::EPSILON {
        return;
    }

    for frame in frames.iter_mut() {
        for value in frame.iter_mut() {
            *value = (*value / max_value)
                .powf(NORMALIZATION_GAMMA)
                .clamp(0.0, 1.0);
        }
    }
}

impl AudioPlayback {
    pub fn new(samples: Vec<f32>, sample_rate: u32) -> Result<Self, AudioError> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or(AudioError::NoOutputDevice)?;
        let supported_config = device.default_output_config()?;
        let stream_config = supported_config.config();
        let shared_samples = Arc::new(samples);
        let total_samples = shared_samples.len() as f64;
        let state = Arc::new(PlaybackState {
            position_samples: AtomicU64::new(0.0f64.to_bits()),
            paused: AtomicBool::new(false),
            pending_seek_samples: AtomicU64::new(0.0f64.to_bits()),
            seek_pending: AtomicBool::new(false),
        });
        let output_config = OutputStreamConfig {
            channels: stream_config.channels as usize,
            source_step: sample_rate as f64 / stream_config.sample_rate.0 as f64,
            total_samples,
        };
        let err_fn = |err| eprintln!("Audio output stream error: {err}");

        let stream = match supported_config.sample_format() {
            SampleFormat::F32 => build_output_stream::<f32>(
                &device,
                &stream_config,
                output_config,
                Arc::clone(&shared_samples),
                Arc::clone(&state),
                err_fn,
            )?,
            SampleFormat::I16 => build_output_stream::<i16>(
                &device,
                &stream_config,
                output_config,
                Arc::clone(&shared_samples),
                Arc::clone(&state),
                err_fn,
            )?,
            SampleFormat::U16 => build_output_stream::<u16>(
                &device,
                &stream_config,
                output_config,
                Arc::clone(&shared_samples),
                Arc::clone(&state),
                err_fn,
            )?,
            other => return Err(AudioError::UnsupportedOutputSampleFormat(other)),
        };

        stream.play()?;

        Ok(Self {
            state,
            sample_rate,
            total_samples,
            _stream: stream,
        })
    }

    pub fn duration_seconds(&self) -> f32 {
        self.total_samples as f32 / self.sample_rate as f32
    }

    pub fn playhead_seconds(&self) -> f32 {
        current_position_samples(&self.state) as f32 / self.sample_rate as f32
    }

    pub fn set_paused(&self, paused: bool) {
        self.state.paused.store(paused, Ordering::Relaxed);
    }

    pub fn seek_to_seconds(&self, seconds: f32) {
        let position_samples = wrap_position_samples(
            seconds.max(0.0) as f64 * self.sample_rate as f64,
            self.total_samples,
        );

        self.state
            .position_samples
            .store(position_samples.to_bits(), Ordering::Relaxed);
        self.state
            .pending_seek_samples
            .store(position_samples.to_bits(), Ordering::Relaxed);
        self.state.seek_pending.store(true, Ordering::Release);
    }
}

fn build_output_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    output_config: OutputStreamConfig,
    samples: Arc<Vec<f32>>,
    state: Arc<PlaybackState>,
    err_fn: impl FnMut(cpal::StreamError) + Send + 'static,
) -> Result<Stream, cpal::BuildStreamError>
where
    T: SizedSample + FromSample<f32>,
{
    device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            write_output_data(data, output_config, &samples, state.as_ref());
        },
        err_fn,
        None,
    )
}

fn write_output_data<T>(
    data: &mut [T],
    output_config: OutputStreamConfig,
    samples: &[f32],
    state: &PlaybackState,
) where
    T: Sample + FromSample<f32>,
{
    if samples.is_empty() {
        for sample in data.iter_mut() {
            *sample = T::from_sample(0.0);
        }
        return;
    }

    let mut position_samples = current_position_samples(state);
    if state.seek_pending.swap(false, Ordering::AcqRel) {
        position_samples = f64::from_bits(state.pending_seek_samples.load(Ordering::Acquire));
    }
    let paused = state.paused.load(Ordering::Relaxed);

    for frame in data.chunks_mut(output_config.channels) {
        let value = if paused {
            0.0
        } else {
            let value = sample_at_position(samples, position_samples);
            position_samples = wrap_position_samples(
                position_samples + output_config.source_step,
                output_config.total_samples,
            );
            value
        };

        let output = T::from_sample(value);
        for sample in frame {
            *sample = output;
        }
    }

    state
        .position_samples
        .store(position_samples.to_bits(), Ordering::Relaxed);
}

fn sample_at_position(samples: &[f32], position_samples: f64) -> f32 {
    let index = position_samples.floor() as usize % samples.len();
    let next_index = (index + 1) % samples.len();
    let frac = (position_samples - index as f64) as f32;

    samples[index] * (1.0 - frac) + samples[next_index] * frac
}

fn current_position_samples(state: &PlaybackState) -> f64 {
    f64::from_bits(state.position_samples.load(Ordering::Relaxed))
}

fn wrap_position_samples(position_samples: f64, total_samples: f64) -> f64 {
    if total_samples <= f64::EPSILON {
        return 0.0;
    }

    position_samples.rem_euclid(total_samples)
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Wav(err) => write!(f, "{err}"),
            Self::NoOutputDevice => write!(f, "No default audio output device available"),
            Self::DefaultOutputConfig(err) => write!(f, "{err}"),
            Self::BuildOutputStream(err) => write!(f, "{err}"),
            Self::PlayStream(err) => write!(f, "{err}"),
            Self::UnsupportedOutputSampleFormat(format) => {
                write!(f, "Unsupported output sample format: {format:?}")
            }
        }
    }
}

impl Error for AudioError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Wav(err) => Some(err),
            Self::DefaultOutputConfig(err) => Some(err),
            Self::BuildOutputStream(err) => Some(err),
            Self::PlayStream(err) => Some(err),
            Self::NoOutputDevice | Self::UnsupportedOutputSampleFormat(_) => None,
        }
    }
}

impl From<hound::Error> for AudioError {
    fn from(value: hound::Error) -> Self {
        Self::Wav(value)
    }
}

impl From<cpal::DefaultStreamConfigError> for AudioError {
    fn from(value: cpal::DefaultStreamConfigError) -> Self {
        Self::DefaultOutputConfig(value)
    }
}

impl From<cpal::BuildStreamError> for AudioError {
    fn from(value: cpal::BuildStreamError) -> Self {
        Self::BuildOutputStream(value)
    }
}

impl From<cpal::PlayStreamError> for AudioError {
    fn from(value: cpal::PlayStreamError) -> Self {
        Self::PlayStream(value)
    }
}
