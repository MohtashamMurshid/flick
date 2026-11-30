//! File-based AVPlayer audio processing. Coefficients and history stay on
//! the render thread. UI edits publish a complete EQ and stereo setting.

// Only macOS's audio tap runs it; elsewhere parts are built for tests.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use crate::player_prefs::{AudioEffects, EQ_BANDS, EQ_LIMIT, StereoMode};
use std::f64::consts::{LN_2, PI};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

pub fn volume_amplitude(volume: f64) -> f32 {
    (volume.max(0.) / 100.).powi(3) as f32
}

#[derive(Default)]
pub struct Parameters {
    // Eleven signed gains in five bits each, followed by the stereo mode.
    // Reading one word avoids mixing bands from two different presets.
    effects: AtomicU64,
    boost: AtomicU32,
}

impl Parameters {
    pub fn set_effects(&self, effects: AudioEffects) {
        let mut bits = 0;
        for (index, gain) in effects
            .equalizer
            .into_iter()
            .chain([effects.preamp])
            .enumerate()
        {
            bits |= (gain.clamp(-EQ_LIMIT, EQ_LIMIT) as u64 & 31) << (index * 5);
        }
        bits |= (effects.stereo as u64) << ((EQ_BANDS.len() + 1) * 5);
        self.effects.store(bits, Ordering::Relaxed);
    }

    pub fn set_volume(&self, volume: f64) {
        self.boost.store(
            volume_amplitude(volume.clamp(100., 1000.)).to_bits(),
            Ordering::Relaxed,
        );
    }

    fn snapshot(&self) -> (u64, f32) {
        (
            self.effects.load(Ordering::Relaxed),
            f32::from_bits(self.boost.load(Ordering::Relaxed)).max(1.),
        )
    }
}

fn decode(mut bits: u64) -> AudioEffects {
    let mut effects = AudioEffects::default();
    for gain in effects.equalizer.iter_mut().chain([&mut effects.preamp]) {
        *gain = ((bits as i8) << 3 >> 3) as i32;
        bits >>= 5;
    }
    effects.stereo = StereoMode::ALL[bits as usize];
    effects
}

#[derive(Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Biquad {
    fn peaking(sample_rate: f64, frequency: u32, gain: i32) -> Option<Self> {
        let w = 2. * PI * f64::from(frequency) / sample_rate;
        if gain == 0 || w >= PI {
            return None;
        }
        let (sin, cos) = w.sin_cos();
        let a = 10_f64.powf(f64::from(gain) / 40.);
        // FFmpeg equalizer=t=o:w=1. The digital octave width includes
        // frequency warping, so a fixed Q would diverge in the top bands.
        let alpha = sin * (LN_2 / 2. * w / sin).sinh();
        if !alpha.is_finite() {
            return Some(Self {
                b0: a * a,
                b1: 0.,
                b2: 0.,
                a1: 0.,
                a2: 0.,
            });
        }
        let a0 = 1. + alpha / a;
        Some(Self {
            b0: (1. + alpha * a) / a0,
            b1: -2. * cos / a0,
            b2: (1. - alpha * a) / a0,
            a1: -2. * cos / a0,
            a2: (1. - alpha / a) / a0,
        })
    }
}

#[derive(Clone, Copy, Default)]
struct History {
    z1: f64,
    z2: f64,
}

impl History {
    fn filter(&mut self, b: Biquad, input: f64) -> f64 {
        let output = b.b0 * input + self.z1;
        self.z1 = b.b1 * input - b.a1 * output + self.z2;
        self.z2 = b.b2 * input - b.a2 * output;
        output
    }
}

pub struct Processor {
    sample_rate: f64,
    last: Option<(u64, f32)>,
    effects: AudioEffects,
    filters: [Option<Biquad>; EQ_BANDS.len()],
    history: Vec<[History; EQ_BANDS.len()]>,
    gain: f64,
    limit: bool,
}

impl Processor {
    pub fn new(sample_rate: f64, channels: usize) -> Self {
        Self {
            sample_rate,
            last: None,
            effects: AudioEffects::default(),
            filters: [None; EQ_BANDS.len()],
            history: vec![[History::default(); EQ_BANDS.len()]; channels],
            gain: 1.,
            limit: false,
        }
    }

    pub fn configure(&mut self, parameters: &Parameters) {
        let settings = parameters.snapshot();
        if self.last == Some(settings) {
            return;
        }
        let (effects, boost) = settings;
        let effects = decode(effects);
        for (index, frequency) in EQ_BANDS.into_iter().enumerate() {
            let gain = effects.equalizer[index];
            if gain != self.effects.equalizer[index] {
                // A band that was off has stale history. One that changes
                // keeps its history, which avoids a click.
                if self.filters[index].is_none() {
                    for channel in &mut self.history {
                        channel[index] = History::default();
                    }
                }
                self.filters[index] = Biquad::peaking(self.sample_rate, frequency, gain);
            }
        }
        self.gain = f64::from(boost) * 10_f64.powf(f64::from(effects.level_db()) / 20.);
        self.limit = self.gain > 1.
            || effects.equalizer.iter().any(|&gain| gain > 0)
            || effects.stereo == StereoMode::Karaoke;
        self.effects = effects;
        self.last = Some(settings);
    }

    pub fn reset(&mut self) {
        self.history.fill([History::default(); EQ_BANDS.len()]);
    }

    fn stereo(&self) -> StereoMode {
        self.effects.stereo
    }

    /// Processes interleaved frames of `channels` samples in place.
    pub fn process_interleaved(&mut self, samples: &mut [f32], channels: usize) {
        for channel in 0..channels {
            self.filter(channel, &mut samples[channel..], channels);
        }
        if channels == 2 && self.stereo() != StereoMode::Stereo {
            for frame in samples.as_chunks_mut::<2>().0 {
                (frame[0], frame[1]) = self.output_pair(frame[0], frame[1]);
            }
        } else {
            self.limit(samples);
        }
    }

    /// Processes one buffer per channel in place.
    pub fn process_planar(&mut self, planes: &mut [&mut [f32]]) {
        for (channel, plane) in planes.iter_mut().enumerate() {
            self.filter(channel, plane, 1);
        }
        if let [left, right] = planes
            && self.stereo() != StereoMode::Stereo
        {
            for (left, right) in left.iter_mut().zip(right.iter_mut()) {
                (*left, *right) = self.output_pair(*left, *right);
            }
        } else {
            for plane in planes {
                self.limit(plane);
            }
        }
    }

    fn filter(&mut self, channel: usize, samples: &mut [f32], stride: usize) {
        if self.gain != 1. {
            for sample in samples.iter_mut().step_by(stride) {
                *sample *= self.gain as f32;
            }
        }
        // Run each active band across the buffer, checking which bands
        // are enabled once per buffer instead of once per sample.
        for (state, filter) in self.history[channel].iter_mut().zip(self.filters) {
            if let Some(filter) = filter {
                for sample in samples.iter_mut().step_by(stride) {
                    *sample = state.filter(filter, f64::from(*sample)) as f32;
                }
            }
        }
    }

    fn output(&self, sample: f32) -> f32 {
        if self.limit {
            soft_limit(sample)
        } else {
            sample
        }
    }

    fn output_pair(&self, left: f32, right: f32) -> (f32, f32) {
        let (left, right) = match self.stereo() {
            StereoMode::Stereo => (left, right),
            StereoMode::Mono => {
                let mono = (left + right) * 0.5;
                (mono, mono)
            }
            StereoMode::Left => (left, left),
            StereoMode::Right => (right, right),
            StereoMode::Reverse => (right, left),
            StereoMode::Karaoke => (left - right, right - left),
        };
        (self.output(left), self.output(right))
    }

    fn limit(&self, samples: &mut [f32]) {
        if self.limit {
            for sample in samples {
                *sample = soft_limit(*sample);
            }
        }
    }
}

fn soft_limit(sample: f32) -> f32 {
    const KNEE: f32 = 0.9;
    let excess = sample.abs() - KNEE;
    if excess > 0. {
        // Continuous slope of 1 at the knee and asymptotic to full scale.
        (1. - (1. - KNEE) / (1. + excess / (1. - KNEE))).copysign(sample)
    } else {
        sample
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player_prefs::EQ_PRESETS;

    #[test]
    fn each_band_peaks_at_its_center_and_the_preset_matches_the_analytic_response() {
        const RATE: f64 = 48_000.;
        let parameters = Parameters::default();
        let mut processor = Processor::new(RATE, 1);
        let mut samples = vec![0.; RATE as usize * 2];
        let rock = EQ_PRESETS
            .iter()
            .find(|(name, _)| *name == "Rock")
            .unwrap()
            .1;

        for (index, frequency) in EQ_BANDS.into_iter().enumerate() {
            let mut isolated = AudioEffects::default();
            isolated.equalizer[index] = 8;
            isolated.preamp = 8; // Cancel the chain's gain compensation for this test.
            for (effects, expected) in [
                (isolated, 8.),
                (
                    AudioEffects {
                        equalizer: rock,
                        preamp: 2,
                        ..Default::default()
                    },
                    analytic_db(RATE, frequency, rock) - 2.,
                ),
            ] {
                parameters.set_effects(effects);
                processor.configure(&parameters);
                processor.reset();
                let w = 2. * PI * f64::from(frequency) / RATE;
                for (index, sample) in samples.iter_mut().enumerate() {
                    *sample = (0.01 * (w * index as f64).sin()) as f32;
                }
                processor.filter(0, &mut samples, 1);
                let settled = &samples[RATE as usize..];
                let power = settled
                    .iter()
                    .map(|sample| f64::from(*sample).powi(2))
                    .sum::<f64>()
                    / settled.len() as f64;
                let measured = 10. * (power / 0.00005).log10();
                assert!(
                    (measured - expected).abs() < 0.05,
                    "{frequency} Hz: {measured} vs {expected} dB"
                );
            }
        }
        assert!(Biquad::peaking(32_000., 16_000, 6).is_none());
    }

    fn analytic_db(rate: f64, frequency: u32, gains: [i32; EQ_BANDS.len()]) -> f64 {
        let w = 2. * PI * f64::from(frequency) / rate;
        EQ_BANDS
            .into_iter()
            .zip(gains)
            .map(|(band, gain)| {
                let center = 2. * PI * f64::from(band) / rate;
                let alpha = center.sin() * (LN_2 * center / (2. * center.sin())).sinh();
                let distance = (w.cos() - center.cos()).powi(2);
                let width = (alpha * w.sin()).powi(2);
                let power = 10_f64.powf(f64::from(gain) / 20.);
                10. * ((distance + width * power) / (distance + width / power)).log10()
            })
            .sum()
    }

    /// Runs two-channel float samples through the FFmpeg command line.
    fn ffmpeg(chain: &str, input: &[f32]) -> anyhow::Result<Vec<f32>> {
        use std::io::{Read, Write};
        use std::process::{Command, Stdio};
        let mut child = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "f32le", "-ar", "48000", "-ac", "2"])
            .args(["-i", "pipe:0", "-af", chain, "-f", "f32le", "pipe:1"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let bytes: Vec<u8> = input
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        let mut output = Vec::new();
        std::thread::scope(|scope| {
            scope.spawn(move || stdin.write_all(&bytes));
            stdout.read_to_end(&mut output)
        })?;
        anyhow::ensure!(child.wait()?.success(), "ffmpeg failed for {chain}");
        Ok(output
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect())
    }

    /// The level of `frequency` in one channel over the last second, in dB.
    fn band_db(samples: &[f32], channel: usize, frequency: u32) -> f64 {
        const RATE: usize = 48_000;
        let tail = &samples[samples.len() - RATE * 2..];
        let (mut sin, mut cos) = (0., 0.);
        for (index, frame) in tail.chunks(2).enumerate() {
            let (s, c) = (2. * PI * f64::from(frequency) * index as f64 / RATE as f64).sin_cos();
            sin += f64::from(frame[channel]) * s;
            cos += f64::from(frame[channel]) * c;
        }
        20. * (2. * sin.hypot(cos) / RATE as f64).log10()
    }

    #[test]
    #[ignore = "needs ffmpeg on PATH"]
    fn matches_the_ffmpeg_chain_libmpv_gets_at_every_band() -> anyhow::Result<()> {
        use crate::player_prefs::PlayerPreferences;
        const RATE: usize = 48_000;
        // A tone at every band center, at different levels and phases in
        // each channel so that the stereo modes change the result.
        let mut input = vec![0_f32; RATE * 3 * 2];
        for (frame, pair) in input.chunks_mut(2).enumerate() {
            let time = frame as f64 / RATE as f64;
            for (index, band) in EQ_BANDS.into_iter().enumerate() {
                let phase = 2. * PI * f64::from(band) * time;
                pair[0] += (0.02 * phase.sin()) as f32;
                pair[1] += (0.01 * (1. + index as f64 / 9.) * (phase + 1.).sin()) as f32;
            }
        }
        let preset = |name| {
            EQ_PRESETS
                .iter()
                .find(|(preset, _)| *preset == name)
                .unwrap()
                .1
        };
        let cases = [
            (preset("Rock"), 2, StereoMode::Stereo),
            (preset("Loudness"), 0, StereoMode::Stereo),
            (preset("Voice"), -3, StereoMode::Stereo),
            (
                [12, -12, 12, -12, 12, -12, 12, -12, 12, -12],
                0,
                StereoMode::Stereo,
            ),
            (
                [-12, 12, -12, 12, -12, 12, -12, 12, -12, 12],
                12,
                StereoMode::Stereo,
            ),
        ]
        .into_iter()
        .chain(
            StereoMode::ALL
                .into_iter()
                .map(|stereo| (preset("Classical"), 0, stereo)),
        )
        .map(|(equalizer, eq_preamp, stereo_mode)| PlayerPreferences {
            equalizer,
            eq_preamp,
            stereo_mode,
            ..Default::default()
        });
        let mut worst: f64 = 0.;
        for preferences in cases {
            // mpv's lavfi=[…] wrapper is not FFmpeg syntax.
            let chain = preferences
                .audio_filter_chain()
                .replace("lavfi=[", "")
                .replace(']', "");
            let expected = ffmpeg(&chain, &input)?;
            let parameters = Parameters::default();
            parameters.set_effects(preferences.native_audio_effects().unwrap());
            let mut processor = Processor::new(RATE as f64, 2);
            processor.configure(&parameters);
            let mut actual = input.clone();
            processor.process_interleaved(&mut actual, 2);
            assert_eq!(actual.len(), expected.len());
            for channel in 0..2 {
                for band in EQ_BANDS {
                    let (ours, theirs) = (
                        band_db(&actual, channel, band),
                        band_db(&expected, channel, band),
                    );
                    worst = worst.max((ours - theirs).abs());
                    assert!(
                        (ours - theirs).abs() < 0.05,
                        "{chain}: channel {channel} at {band} Hz is {ours:.3} dB, FFmpeg {theirs:.3} dB"
                    );
                }
            }
        }
        eprintln!("Largest band difference from FFmpeg: {worst:.5} dB");
        Ok(())
    }

    #[test]
    fn boost_uses_the_cubic_curve_and_soft_limits_peaks() {
        assert_eq!(volume_amplitude(0.), 0.);
        assert_eq!(volume_amplitude(50.), 0.125);
        assert_eq!(volume_amplitude(100.), 1.);
        assert_eq!(volume_amplitude(150.), 3.375);
        let parameters = Parameters::default();
        let mut dsp = Processor::new(48_000., 1);
        parameters.set_volume(150.);
        dsp.configure(&parameters);
        let mut samples = [0.125, 0.5, 1., -1., 0.];
        dsp.filter(0, &mut samples, 1);
        dsp.limit(&mut samples);
        assert_eq!(samples[0], 0.125 * 3.375);
        assert!(samples[1] > 0.9 && samples[1] < samples[2] && samples[2] < 1.);
        assert_eq!(samples[2], -samples[3]);
        assert_eq!(samples[4], 0.);
        assert_eq!(soft_limit(0.9), 0.9);
        parameters.set_volume(80.);
        dsp.configure(&parameters);
        let mut unity = [1., -1.];
        dsp.filter(0, &mut unity, 1);
        dsp.limit(&mut unity);
        assert_eq!(unity, [1., -1.]);
    }

    #[test]
    fn stereo_modes_match_the_mpv_pan_matrices() {
        let parameters = Parameters::default();
        let mut dsp = Processor::new(48_000., 2);
        for (stereo, expected) in StereoMode::ALL.into_iter().zip([
            (0.5, 0.25),
            (0.375, 0.375),
            (0.5, 0.5),
            (0.25, 0.25),
            (0.25, 0.5),
            (0.25, -0.25),
        ]) {
            parameters.set_effects(AudioEffects {
                stereo,
                ..Default::default()
            });
            dsp.configure(&parameters);
            assert_eq!(dsp.output_pair(0.5, 0.25), expected);
        }
        assert_eq!(dsp.output_pair(0.5, 0.5), (0., 0.));
    }

    #[test]
    fn preset_handoff_reads_complete_settings_during_ui_updates() {
        let parameters = Parameters::default();
        let a = AudioEffects {
            equalizer: [12; 10],
            preamp: -12,
            stereo: StereoMode::Right,
        };
        let b = AudioEffects {
            equalizer: [-9; 10],
            preamp: 5,
            stereo: StereoMode::Karaoke,
        };
        parameters.set_effects(a);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..20_000 {
                    parameters.set_effects(a);
                    parameters.set_effects(b);
                }
            });
            for _ in 0..20_000 {
                let effects = decode(parameters.snapshot().0);
                assert!(effects == a || effects == b, "{effects:?}");
            }
        });
        assert_eq!(decode(parameters.snapshot().0), b);
    }
}
