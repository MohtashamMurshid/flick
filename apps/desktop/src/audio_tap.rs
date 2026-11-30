//! Attaches the Rust audio processor to a file-based AVPlayerItem.

use crate::audio_dsp::{Parameters, Processor};
use crate::player_prefs::{AudioEffects, StereoMode};
use objc2::encode::{Encoding, RefEncode};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{self, NonNull};
use std::slice;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

const PRE_EFFECTS: u32 = 1 << 0;
const START_OF_STREAM: u32 = 1 << 8;
const FLOAT: u32 = 1 << 0;
const BIG_ENDIAN: u32 = 1 << 1;
const NON_INTERLEAVED: u32 = 1 << 5;
const LPCM: u32 = u32::from_be_bytes(*b"lpcm");

#[repr(C)]
struct AudioProcessingTap {
    _private: [u8; 0],
}

// SAFETY: MTAudioProcessingTapRef is a pointer to this opaque C type.
unsafe impl RefEncode for AudioProcessingTap {
    const ENCODING_REF: Encoding =
        Encoding::Pointer(&Encoding::Struct("opaqueMTAudioProcessingTap", &[]));
}

type TapRef = *mut AudioProcessingTap;

// MTAudioProcessingTap.h uses #pragma pack(push, 4).
#[repr(C, packed(4))]
struct Callbacks {
    version: i32,
    client_info: *mut c_void,
    init: unsafe extern "C" fn(TapRef, *mut c_void, *mut *mut c_void),
    finalize: unsafe extern "C" fn(TapRef),
    prepare: unsafe extern "C" fn(TapRef, isize, *const StreamFormat),
    unprepare: unsafe extern "C" fn(TapRef),
    process: unsafe extern "C" fn(TapRef, isize, u32, *mut AudioBufferList, *mut isize, *mut u32),
}

#[repr(C)]
struct StreamFormat {
    sample_rate: f64,
    format_id: u32,
    flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels_per_frame: u32,
    bits_per_channel: u32,
    reserved: u32,
}

#[repr(C)]
struct AudioBuffer {
    channels: u32,
    bytes: u32,
    data: *mut c_void,
}

#[repr(C)]
struct AudioBufferList {
    count: u32,
    first: AudioBuffer,
}

#[link(name = "MediaToolbox", kind = "framework")]
unsafe extern "C" {
    fn MTAudioProcessingTapCreate(
        allocator: *const c_void,
        callbacks: *const Callbacks,
        flags: u32,
        tap_out: *mut TapRef,
    ) -> i32;
    fn MTAudioProcessingTapGetStorage(tap: TapRef) -> *mut c_void;
    fn MTAudioProcessingTapGetSourceAudio(
        tap: TapRef,
        frames: isize,
        buffers: *mut AudioBufferList,
        flags: *mut u32,
        time_range: *mut c_void,
        frames_out: *mut isize,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *const c_void);
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    fn CMAudioFormatDescriptionGetStreamBasicDescription(
        description: *const c_void,
    ) -> *const StreamFormat;
}

#[repr(u8)]
enum Format {
    // Zero means prepare has yet to report a format.
    Stereo = 1,
    OtherChannels,
    Unsupported,
}

#[derive(Default)]
struct Shared {
    parameters: Parameters,
    format: AtomicU8,
    /// Frames processed, for the log.
    frames: AtomicU64,
    #[cfg(test)]
    capture: Option<Arc<tests::Capture>>,
}

pub struct Tap {
    shared: Arc<Shared>,
    stereo_source: bool,
}

impl Tap {
    /// The caller supplies a live item and its single audio track, on the
    /// player thread and within its autorelease pool.
    pub unsafe fn attach(item: NonNull<AnyObject>, track: NonNull<AnyObject>) -> Option<Self> {
        // SAFETY: the caller supplies live AVFoundation objects. The item
        // copies the mix, which retains its parameters and the tap.
        unsafe {
            let (tap, mix) = Self::create_mix(track, Shared::default())?;
            let _: () = msg_send![item.as_ptr(), setAudioMix: mix];
            Some(tap)
        }
    }

    unsafe fn create_mix(
        track: NonNull<AnyObject>,
        shared: Shared,
    ) -> Option<(Self, *mut AnyObject)> {
        let shared = Arc::new(shared);
        let callbacks = Callbacks {
            version: 0,
            client_info: ptr::from_ref(&shared).cast_mut().cast(),
            init,
            finalize,
            prepare,
            unprepare,
            process,
        };
        // SAFETY: init runs synchronously and takes its own Arc. Input
        // parameters retain the tap, and the mix retains the parameters.
        unsafe {
            let mut tap = ptr::null_mut();
            let status = MTAudioProcessingTapCreate(ptr::null(), &callbacks, PRE_EFFECTS, &mut tap);
            if status != 0 || tap.is_null() {
                return None;
            }
            let parameters: *mut AnyObject = msg_send![
                class!(AVMutableAudioMixInputParameters), audioMixInputParametersWithTrack: track.as_ptr()
            ];
            let mix: *mut AnyObject = msg_send![class!(AVMutableAudioMix), audioMix];
            if !parameters.is_null() && !mix.is_null() {
                let _: () = msg_send![parameters, setAudioTapProcessor: tap];
                let inputs: *mut AnyObject =
                    msg_send![class!(NSArray), arrayWithObject: parameters];
                let _: () = msg_send![mix, setInputParameters: inputs];
            }
            CFRelease(tap.cast());
            if parameters.is_null() || mix.is_null() {
                return None;
            }
            let descriptions: *mut AnyObject = msg_send![track.as_ptr(), formatDescriptions];
            let count: usize = msg_send![descriptions, count];
            let stereo_source = count > 0
                && (0..count).all(|index| {
                    let description: *mut AnyObject = msg_send![descriptions, objectAtIndex: index];
                    CMAudioFormatDescriptionGetStreamBasicDescription(description.cast())
                        .as_ref()
                        .is_some_and(|format| format.channels_per_frame == 2)
                });
            Some((
                Self {
                    shared,
                    stereo_source,
                },
                mix,
            ))
        }
    }

    pub fn supports(&self, effects: AudioEffects) -> bool {
        let format = self.shared.format.load(Ordering::Relaxed);
        format != Format::Unsupported as u8
            && (effects.stereo == StereoMode::Stereo
                || (self.stereo_source && format != Format::OtherChannels as u8))
    }

    pub fn set_effects(&self, effects: AudioEffects) {
        self.shared.parameters.set_effects(effects);
    }

    pub fn set_volume(&self, volume: f64) {
        self.shared.parameters.set_volume(volume);
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        let frames = self.shared.frames.load(Ordering::Relaxed);
        tracing::debug!(frames, "AVFoundation audio tap closed");
    }
}

struct State {
    shared: Arc<Shared>,
    prepared: Option<Prepared>,
}

unsafe extern "C" fn init(_tap: TapRef, client_info: *mut c_void, out: *mut *mut c_void) {
    // SAFETY: client_info points to the Arc in attach_with, which is
    // live throughout the synchronous call to MTAudioProcessingTapCreate.
    unsafe {
        let shared = (*client_info.cast::<Arc<Shared>>()).clone();
        *out = Box::into_raw(Box::new(State {
            shared,
            prepared: None,
        }))
        .cast();
    }
}

unsafe extern "C" fn finalize(tap: TapRef) {
    // SAFETY: MediaToolbox calls this once, after all other callbacks.
    unsafe {
        drop(Box::from_raw(
            MTAudioProcessingTapGetStorage(tap).cast::<State>(),
        ))
    }
}

unsafe extern "C" fn prepare(tap: TapRef, _: isize, format: *const StreamFormat) {
    // SAFETY: MediaToolbox supplies a valid format and serializes callbacks
    // for this tap. Only those callbacks access its mutable State.
    unsafe {
        let state = &mut *MTAudioProcessingTapGetStorage(tap).cast::<State>();
        state.prepared = Prepared::new(&*format);
        let status = match &state.prepared {
            Some(prepared) if prepared.channels == 2 => Format::Stereo,
            Some(_) => Format::OtherChannels,
            None => Format::Unsupported,
        };
        state.shared.format.store(status as u8, Ordering::Relaxed);
        #[cfg(test)]
        if let Some(capture) = &state.shared.capture {
            capture
                .sample_rate
                .store((*format).sample_rate.to_bits(), Ordering::Relaxed);
        }
    }
}

unsafe extern "C" fn unprepare(tap: TapRef) {
    // SAFETY: MediaToolbox has stopped invoking process for this format.
    unsafe { (*MTAudioProcessingTapGetStorage(tap).cast::<State>()).prepared = None }
}

unsafe extern "C" fn process(
    tap: TapRef,
    frames: isize,
    _: u32,
    buffers: *mut AudioBufferList,
    frames_out: *mut isize,
    flags_out: *mut u32,
) {
    // SAFETY: MediaToolbox owns the buffer list and all source samples. Its
    // pointers remain valid until this callback returns.
    unsafe {
        *frames_out = 0;
        *flags_out = 0;
        if MTAudioProcessingTapGetSourceAudio(
            tap,
            frames,
            buffers,
            flags_out,
            ptr::null_mut(),
            frames_out,
        ) != 0
        {
            *frames_out = 0;
            return;
        }
        let state = &mut *MTAudioProcessingTapGetStorage(tap).cast::<State>();
        if let Some(prepared) = &mut state.prepared
            && *frames_out > 0
        {
            if *flags_out & START_OF_STREAM != 0 {
                prepared.dsp.reset();
            }
            prepared.dsp.configure(&state.shared.parameters);
            let processed = prepared.apply(buffers, *frames_out as usize);
            if processed {
                state
                    .shared
                    .frames
                    .fetch_add(*frames_out as u64, Ordering::Relaxed);
            } else {
                state
                    .shared
                    .format
                    .store(Format::Unsupported as u8, Ordering::Relaxed);
            }
            #[cfg(test)]
            if processed && let Some(capture) = &state.shared.capture {
                let first = &(*buffers).first;
                let stride = if prepared.planar {
                    1
                } else {
                    prepared.channels
                };
                capture.record(
                    slice::from_raw_parts(first.data.cast(), *frames_out as usize * stride),
                    stride,
                );
            }
        }
    }
}

struct Prepared {
    planar: bool,
    channels: usize,
    dsp: Processor,
}

impl Prepared {
    fn new(format: &StreamFormat) -> Option<Self> {
        let planar = format.flags & NON_INTERLEAVED != 0;
        let channels = format.channels_per_frame;
        let stride = if planar { 1 } else { channels };
        if format.format_id != LPCM
            || format.flags & (FLOAT | BIG_ENDIAN) != FLOAT
            || format.bits_per_channel != 32
            || !(1..=32).contains(&channels)
            || format.bytes_per_frame != stride * size_of::<f32>() as u32
            || !format.sample_rate.is_finite()
            || format.sample_rate <= 0.
        {
            return None;
        }
        Some(Self {
            planar,
            channels: channels as usize,
            dsp: Processor::new(format.sample_rate, channels as usize),
        })
    }

    unsafe fn apply(&mut self, list: *mut AudioBufferList, frames: usize) -> bool {
        let (count, stride) = if self.planar {
            (self.channels, 1)
        } else {
            (1, self.channels)
        };
        let samples = frames.saturating_mul(stride);
        // SAFETY: Core Audio provides count entries in this variable-size
        // struct, and its sample buffers are disjoint and writable.
        unsafe {
            if (*list).count as usize != count {
                return false;
            }
            let buffers = slice::from_raw_parts(ptr::addr_of!((*list).first), count);
            if buffers.iter().any(|buffer| {
                buffer.channels as usize != stride
                    || buffer.bytes as usize / size_of::<f32>() < samples
                    || buffer.data.is_null()
                    || !buffer.data.cast::<f32>().is_aligned()
            }) {
                return false;
            }
            if self.planar {
                // At most 32 channels, checked in new: no allocation here.
                let mut planes: [&mut [f32]; 32] = Default::default();
                for (plane, buffer) in planes.iter_mut().zip(buffers) {
                    *plane = slice::from_raw_parts_mut(buffer.data.cast(), samples);
                }
                self.dsp.process_planar(&mut planes[..count]);
            } else {
                let samples = slice::from_raw_parts_mut(buffers[0].data.cast(), samples);
                self.dsp.process_interleaved(samples, self.channels);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::av_engine::mac::file_url;
    use objc2::rc::autoreleasepool;
    use std::f64::consts::TAU;
    use std::io::{BufWriter, Write};
    use std::sync::atomic::{AtomicU32, AtomicUsize};

    const RATE: usize = 48_000;

    #[repr(C)]
    struct SampleBuffer {
        _private: [u8; 0],
    }

    // SAFETY: CMSampleBufferRef points to this opaque CoreMedia type.
    unsafe impl RefEncode for SampleBuffer {
        const ENCODING_REF: Encoding =
            Encoding::Pointer(&Encoding::Struct("opaqueCMSampleBuffer", &[]));
    }

    pub(super) struct Capture {
        samples: Box<[AtomicU32]>,
        pub(super) sample_rate: AtomicU64,
        written: AtomicUsize,
    }

    impl Capture {
        fn new() -> Self {
            Self {
                samples: (0..RATE * 6).map(|_| AtomicU32::new(0)).collect(),
                sample_rate: AtomicU64::new(0),
                written: AtomicUsize::new(0),
            }
        }

        pub(super) fn record(&self, samples: &[f32], stride: usize) {
            let start = self.written.load(Ordering::Relaxed);
            let mut end = start;
            for (output, &sample) in self.samples[start..]
                .iter()
                .zip(samples.iter().step_by(stride))
            {
                output.store(sample.to_bits(), Ordering::Relaxed);
                end += 1;
            }
            self.written.store(end, Ordering::Release);
        }

        unsafe fn read_through(&self, output: *mut AnyObject, frames: usize) -> usize {
            // SAFETY: output is live and its reader has started. Each sample
            // buffer is owned and released here.
            unsafe {
                while self.written.load(Ordering::Acquire) < frames {
                    let sample: *mut SampleBuffer = msg_send![output, copyNextSampleBuffer];
                    assert!(
                        !sample.is_null(),
                        "Audio tap ran out of samples before {frames} frames"
                    );
                    CFRelease(sample.cast());
                }
            }
            self.written.load(Ordering::Acquire)
        }

        fn level_db(&self, start: usize, frequency: f64) -> f64 {
            let rate = f64::from_bits(self.sample_rate.load(Ordering::Relaxed));
            let count = rate as usize / 4;
            assert!(self.written.load(Ordering::Acquire) >= start + count);
            let (mut sin, mut cos) = (0., 0.);
            for (index, bits) in self.samples[start..start + count].iter().enumerate() {
                let (s, c) = (TAU * frequency * index as f64 / rate).sin_cos();
                let sample = f64::from(f32::from_bits(bits.load(Ordering::Relaxed)));
                sin += sample * s;
                cos += sample * c;
            }
            20. * (2. * sin.hypot(cos) / count as f64).log10()
        }
    }

    fn write_tone(file: &std::path::Path) -> std::io::Result<()> {
        let mut output = BufWriter::new(std::fs::File::create(file)?);
        let bytes = (RATE * 6 * 4) as u32;
        output.write_all(b"RIFF")?;
        output.write_all(&(bytes + 36).to_le_bytes())?;
        output.write_all(b"WAVEfmt ")?;
        output.write_all(&16_u32.to_le_bytes())?;
        output.write_all(&1_u16.to_le_bytes())?; // PCM.
        output.write_all(&2_u16.to_le_bytes())?;
        output.write_all(&(RATE as u32).to_le_bytes())?;
        output.write_all(&(RATE as u32 * 4).to_le_bytes())?;
        output.write_all(&4_u16.to_le_bytes())?;
        output.write_all(&16_u16.to_le_bytes())?;
        output.write_all(b"data")?;
        output.write_all(&bytes.to_le_bytes())?;
        for frame in 0..RATE * 6 {
            let phase = TAU * frame as f64 / RATE as f64;
            let sample = (0.03
                * f64::from(i16::MAX)
                * ((phase * 1000.).sin() + (phase * 4000.).sin())) as i16;
            output.write_all(&sample.to_le_bytes())?;
            output.write_all(&sample.to_le_bytes())?;
        }
        output.flush()
    }

    #[test]
    #[ignore = "renders a generated tone through AVFoundation's audio mix"]
    fn real_avfoundation_audio_tap() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let file = directory.path().join("tones.wav");
        write_tone(&file)?;
        autoreleasepool(|_| {
            let capture = Arc::new(Capture::new());
            // AVAssetReader runs the same audio mix as AVPlayer. AVPlayerItem
            // never becomes ready unless the main thread runs the main
            // queue, and libtest's main thread only waits for results.
            // SAFETY: the asset, tracks and reader are live through this pool.
            unsafe {
                let asset: *mut AnyObject = msg_send![
                    class!(AVURLAsset), URLAssetWithURL: file_url(&file).unwrap(), options: ptr::null_mut::<AnyObject>()
                ];
                let tracks = crate::av_engine::mac::tracks(asset, "soun");
                let track = NonNull::new(tracks[0]).unwrap();
                let (tap, mix) = Tap::create_mix(
                    track,
                    Shared {
                        capture: Some(capture.clone()),
                        ..Default::default()
                    },
                )
                .expect("create audio tap");
                let tracks: *mut AnyObject =
                    msg_send![class!(NSArray), arrayWithObject: track.as_ptr()];
                let mut error: *mut AnyObject = ptr::null_mut();
                let reader: *mut AnyObject = msg_send![
                    class!(AVAssetReader), assetReaderWithAsset: asset, error: &mut error
                ];
                assert!(!reader.is_null());
                let output: *mut AnyObject = msg_send![
                    class!(AVAssetReaderAudioMixOutput), assetReaderAudioMixOutputWithAudioTracks: tracks,
                    audioSettings: ptr::null_mut::<AnyObject>()
                ];
                assert!(!output.is_null());
                let _: () = msg_send![output, setAudioMix: mix];
                let _: () = msg_send![reader, addOutput: output];
                let started: bool = msg_send![reader, startReading];
                assert!(started);
                let end = capture.read_through(output, RATE / 2);
                let flat = [
                    capture.level_db(RATE / 4, 1000.),
                    capture.level_db(RATE / 4, 4000.),
                ];
                tap.set_volume(150.);
                let start = capture.read_through(output, end + RATE);
                let end = capture.read_through(output, start + RATE / 4);
                let boosted = [
                    capture.level_db(start, 1000.),
                    capture.level_db(start, 4000.),
                ];
                let mut effects = AudioEffects::default();
                effects.equalizer[5] = 6;
                tap.set_effects(effects);
                let start = capture.read_through(output, end + RATE);
                capture.read_through(output, start + RATE / 4);
                let equalized = [
                    capture.level_db(start, 1000.),
                    capture.level_db(start, 4000.),
                ];
                let _: () = msg_send![reader, cancelReading];
                eprintln!(
                    "Tap levels (1 kHz, 4 kHz) in dBFS, flat {flat:?}, boosted {boosted:?}, EQ {equalized:?}"
                );
                let boost_db = 20. * 3.375_f64.log10();
                for (flat, boosted) in flat.into_iter().zip(boosted) {
                    assert!((flat - 20. * 0.03_f64.log10()).abs() < 0.5);
                    assert!((boosted - flat - boost_db).abs() < 0.2);
                }
                assert!(
                    (equalized[0] - boosted[0]).abs() < 0.2,
                    "6 dB band should offset 6 dB headroom"
                );
                assert!(
                    (equalized[1] - boosted[1] + 5.8).abs() < 0.4,
                    "4 kHz should retain the headroom"
                );
                assert!(tap.supports(effects));
                assert!(tap.shared.frames.load(Ordering::Relaxed) >= start as u64);
            }
        });
        Ok(())
    }

    #[test]
    fn processes_interleaved_and_planar_float_stereo() {
        let mut format = StreamFormat {
            sample_rate: 48_000.,
            format_id: LPCM,
            flags: FLOAT,
            bytes_per_packet: 8,
            frames_per_packet: 1,
            bytes_per_frame: 8,
            channels_per_frame: 2,
            bits_per_channel: 32,
            reserved: 0,
        };
        let parameters = Parameters::default();
        parameters.set_volume(150.);
        parameters.set_effects(AudioEffects {
            stereo: StereoMode::Reverse,
            ..Default::default()
        });
        let mut packed = [0.125_f32, 0.25, -0.125, -0.25];
        let mut list = AudioBufferList {
            count: 1,
            first: AudioBuffer {
                channels: 2,
                bytes: 16,
                data: packed.as_mut_ptr().cast(),
            },
        };
        let mut interleaved = Prepared::new(&format).unwrap();
        interleaved.dsp.configure(&parameters);
        // SAFETY: the list has one entry and two complete interleaved frames.
        assert!(unsafe { interleaved.apply(&mut list, 2) });
        assert_eq!(packed, [0.84375, 0.421875, -0.84375, -0.421875]);

        format.flags |= NON_INTERLEAVED;
        format.bytes_per_frame = 4;
        format.bytes_per_packet = 4;
        let mut planar = Prepared::new(&format).unwrap();
        planar.dsp.configure(&parameters);
        let mut left = [0.125_f32, -0.125];
        let mut right = [0.25_f32, -0.25];
        #[repr(C)]
        struct PlanarList {
            count: u32,
            buffers: [AudioBuffer; 2],
        }
        let mut list = PlanarList {
            count: 2,
            buffers: [
                AudioBuffer {
                    channels: 1,
                    bytes: 8,
                    data: left.as_mut_ptr().cast(),
                },
                AudioBuffer {
                    channels: 1,
                    bytes: 8,
                    data: right.as_mut_ptr().cast(),
                },
            ],
        };
        // SAFETY: two valid entries follow the same header as AudioBufferList.
        assert!(unsafe { planar.apply(ptr::from_mut(&mut list).cast(), 2) });
        assert_eq!(left, [packed[0], packed[2]]);
        assert_eq!(right, [packed[1], packed[3]]);
        format.bits_per_channel = 16;
        assert!(Prepared::new(&format).is_none());
    }
}
