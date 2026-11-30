//! Read uncompressed tx3g samples from a local asset on a subtitle worker.

use crate::av_engine::mac::{CMTime, file_url, rust_string, seconds, subtype, tracks};
use crate::subtitles::{Caption, Cue, decode};
use anyhow::{Context, Result, ensure};
use objc2::encode::{Encoding, RefEncode};
use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
struct SampleBuffer {
    _private: [u8; 0],
}

// SAFETY: the pointer is the opaque CoreMedia CMSampleBufferRef.
unsafe impl RefEncode for SampleBuffer {
    const ENCODING_REF: Encoding =
        Encoding::Pointer(&Encoding::Struct("opaqueCMSampleBuffer", &[]));
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    fn CMSampleBufferGetPresentationTimeStamp(sample: *const c_void) -> CMTime;
    fn CMSampleBufferGetDuration(sample: *const c_void) -> CMTime;
    fn CMSampleBufferGetDataBuffer(sample: *const c_void) -> *const c_void;
    fn CMBlockBufferGetDataLength(block: *const c_void) -> usize;
    fn CMBlockBufferCopyDataBytes(
        block: *const c_void,
        offset: usize,
        size: usize,
        out: *mut c_void,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *const c_void);
}

pub struct TextTrack {
    pub id: i64,
    number: i32,
    pub enabled: bool,
    pub language: String,
}

unsafe fn text_tracks(asset: *mut AnyObject) -> Vec<*mut AnyObject> {
    // SAFETY: the caller holds the asset for the duration of its track access.
    unsafe {
        ["sbtl", "clcp", "text"]
            .into_iter()
            .flat_map(|kind| tracks(asset, kind))
            .collect()
    }
}

pub unsafe fn probe(asset: *mut AnyObject) -> Option<Vec<TextTrack>> {
    // SAFETY: callers pass a live asset whose tracks outlive this enumeration.
    unsafe {
        let mut source = text_tracks(asset);
        source.sort_by_key(|track| {
            let id: i32 = msg_send![*track, trackID];
            id
        });
        source
            .into_iter()
            .enumerate()
            .map(|(index, track)| {
                if subtype(track) != u32::from_be_bytes(*b"tx3g") {
                    return None;
                }
                let language: *mut AnyObject = msg_send![track, extendedLanguageTag];
                let language = if language.is_null() {
                    msg_send![track, languageCode]
                } else {
                    language
                };
                Some(TextTrack {
                    id: index as i64 + 1,
                    number: msg_send![track, trackID],
                    enabled: msg_send![track, isEnabled],
                    language: rust_string(language),
                })
            })
            .collect()
    }
}

pub fn read(path: &Path, track: &TextTrack, cancelled: &AtomicBool) -> Result<Vec<Cue>> {
    autoreleasepool(|_| {
        let url = file_url(path).context("Cannot open subtitle asset")?;
        // SAFETY: Objective-C objects live in this autorelease pool, and each
        // copied sample is released after its data has been read.
        unsafe {
            let asset: *mut AnyObject = msg_send![class!(AVURLAsset), URLAssetWithURL: url, options: std::ptr::null_mut::<AnyObject>()];
            ensure!(!asset.is_null(), "Cannot open subtitle asset");
            let source = text_tracks(asset)
                .into_iter()
                .find(|candidate| {
                    let number: i32 = msg_send![*candidate, trackID];
                    number == track.number
                })
                .context("Missing tx3g track")?;
            let reader: *mut AnyObject = msg_send![class!(AVAssetReader), assetReaderWithAsset: asset, error: std::ptr::null_mut::<*mut AnyObject>()];
            ensure!(!reader.is_null(), "Cannot create subtitle asset reader");
            let output: *mut AnyObject = msg_send![class!(AVAssetReaderTrackOutput), assetReaderTrackOutputWithTrack: source, outputSettings: std::ptr::null_mut::<AnyObject>()];
            let can_add: bool = msg_send![reader, canAddOutput: output];
            ensure!(can_add, "Cannot read tx3g track");
            let _: () = msg_send![reader, addOutput: output];
            let started: bool = msg_send![reader, startReading];
            ensure!(started, "Cannot start subtitle reader");
            let mut cues = Vec::new();
            while !cancelled.load(Ordering::Relaxed) {
                let sample: *const SampleBuffer = msg_send![output, copyNextSampleBuffer];
                if sample.is_null() {
                    break;
                }
                let cue = sample_cue(sample.cast());
                CFRelease(sample.cast());
                cues.extend(cue?);
            }
            if cancelled.load(Ordering::Relaxed) {
                let _: () = msg_send![reader, cancelReading];
            } else {
                let status: isize = msg_send![reader, status];
                ensure!(status == 2, "Subtitle asset reader did not finish");
            }
            Ok(cues)
        }
    })
}

unsafe fn sample_cue(sample: *const c_void) -> Result<Option<Cue>> {
    // SAFETY: the sample and its data buffer remain live during extraction.
    unsafe {
        let block = CMSampleBufferGetDataBuffer(sample);
        if block.is_null() {
            return Ok(None);
        }
        let size = CMBlockBufferGetDataLength(block);
        ensure!((2..=1024 * 1024).contains(&size), "Invalid tx3g sample");
        let mut bytes = vec![0u8; size];
        let status = CMBlockBufferCopyDataBytes(block, 0, size, bytes.as_mut_ptr().cast());
        ensure!(status == 0, "Could not copy tx3g sample");
        let length = usize::from(u16::from_be_bytes([bytes[0], bytes[1]]));
        if length == 0 {
            return Ok(None);
        }
        // Optional modifier atoms carry authoring such as karaoke or explicit
        // positioning. Let libmpv/FFmpeg handle those tracks.
        ensure!(length + 2 == size, "Styled tx3g sample");
        let start = seconds(CMSampleBufferGetPresentationTimeStamp(sample));
        let end = start + seconds(CMSampleBufferGetDuration(sample));
        let caption = Caption::plain(&decode(&bytes[2..])?);
        Ok(Cue::new(start, end, caption))
    }
}
