//! Native macOS live capture. The playback actor owns the session; sample
//! delivery is serialized on a dispatch queue shared by both data outputs.

use crate::capture_stream::{CaptureStream, Format};
use crate::i18n::{tr, trf};
use crate::playback::StreamOpener;
use anyhow::{Context as _, Result, anyhow, ensure};
use block2::RcBlock;
use objc2::encode::{Encode, Encoding};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, Bool};
use objc2::{AnyThread, DefinedClass, class, define_class, msg_send};
use objc2_foundation::{NSObject, NSString};
use std::collections::BTreeMap;
use std::ffi::{CStr, c_void};
use std::io;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

pub(crate) const PROTOCOL: &str = "flickcapture";
pub(crate) const MPV_OPTIONS: &[(&str, &str)] = &[
    ("demuxer-lavf-format", "matroska"),
    ("demuxer-lavf-probesize", "32768"),
    ("demuxer-lavf-analyzeduration", "0.2"),
    ("cache", "no"),
    ("cache-pause", "no"),
    ("demuxer-readahead-secs", "0.1"),
    ("demuxer-max-back-bytes", "0"),
    ("keep-open", "no"),
    ("ytdl", "no"),
];
const PREFIX: &str = "flickcapture://";
const SCREEN_FPS: u64 = 30;
const NV12_VIDEO_RANGE: u32 = u32::from_be_bytes(*b"420v");

#[derive(Clone, Debug, PartialEq, Eq)]
enum Video {
    Screen { display: u32, cursor: bool },
    Camera(String),
}

#[derive(Clone)]
struct Inputs {
    video: Option<Video>,
    audio: Option<String>,
}

#[derive(Clone)]
pub(crate) struct Device {
    pub(crate) label: String,
    pub(crate) detail: Option<String>,
    inputs: Inputs,
}

impl Device {
    pub(crate) async fn authorize(&self) -> Result<()> {
        match &self.inputs.video {
            Some(Video::Screen { .. }) => {
                // SAFETY: called on the application thread for a user-selected screen.
                let allowed =
                    unsafe { CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() };
                ensure!(
                    allowed,
                    tr("Allow Screen Recording for Flick in System Settings.")
                );
            }
            Some(Video::Camera(_)) => {
                ensure!(
                    authorize_av(c"vide").await,
                    tr("Allow Camera access for Flick in System Settings.")
                );
            }
            None => {}
        }
        if self.inputs.audio.is_some() {
            ensure!(
                authorize_av(c"soun").await,
                tr("Allow Microphone access for Flick in System Settings.")
            );
        }
        Ok(())
    }
}

pub(crate) fn session_url() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{PREFIX}{serial}")
}

pub(super) fn unavailable() -> &'static str {
    tr("Could not read the capture device. Try reopening it.")
}

pub(crate) fn is_capture(url: &str) -> bool {
    url.starts_with(PREFIX)
}

async fn authorize_av(media_type: &CStr) -> bool {
    let (send, receive) = tokio::sync::oneshot::channel();
    let pending = autoreleasepool(|_| {
        let media_type = NSString::from_str(media_type.to_str().unwrap());
        // SAFETY: both media type values are documented for these class
        // methods. AVFoundation retains the completion block if needed.
        unsafe {
            let status: isize =
                msg_send![class!(AVCaptureDevice), authorizationStatusForMediaType: &*media_type];
            match status {
                3 => return Some(true), // AVAuthorizationStatusAuthorized
                0 => {}                 // AVAuthorizationStatusNotDetermined
                _ => return Some(false),
            }
            let send = Mutex::new(Some(send));
            let completion = RcBlock::new(move |granted: Bool| {
                if let Some(send) = send.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    let _ = send.send(granted.as_bool());
                }
            });
            let _: () = msg_send![class!(AVCaptureDevice),
                requestAccessForMediaType: &*media_type, completionHandler: &*completion];
        }
        None
    });
    match pending {
        Some(allowed) => allowed,
        None => receive.await.unwrap_or(false),
    }
}

fn screen_label(index: usize) -> String {
    trf("Capture screen {0}", &[&index])
}

fn add_video(
    devices: &mut Vec<Device>,
    label: String,
    detail: Option<String>,
    video: Video,
    microphone: Option<&(String, String)>,
) {
    devices.push(Device {
        label: label.clone(),
        detail: detail.clone(),
        inputs: Inputs {
            video: Some(video.clone()),
            audio: None,
        },
    });
    if let Some((id, name)) = microphone {
        devices.push(Device {
            label: format!("{label} + {name}"),
            detail,
            inputs: Inputs {
                video: Some(video),
                audio: Some(id.clone()),
            },
        });
    }
}

/// Devices are opened by native IDs, so identical names and machines whose
/// display order changes don't redirect a selected entry to another input.
pub(crate) fn devices() -> Vec<Device> {
    autoreleasepool(|_| {
        // SAFETY: AppKit's NSScreen is queried by the application thread.
        // All returned Objective-C objects remain alive in this pool.
        unsafe {
            let cameras = av_devices("vide");
            let microphones = av_devices("soun");
            let media_type = NSString::from_str("soun");
            let default: Option<Retained<AnyObject>> =
                msg_send![class!(AVCaptureDevice), defaultDeviceWithMediaType: &*media_type];
            let default_id = default.as_deref().and_then(device_id);
            let microphone = microphones
                .iter()
                .find(|(id, _)| Some(id) == default_id.as_ref());
            let mut devices = Vec::new();
            for (id, name) in cameras {
                add_video(&mut devices, name, None, Video::Camera(id), microphone);
            }
            let screens: Retained<AnyObject> = msg_send![class!(NSScreen), screens];
            let count: usize = msg_send![&*screens, count];
            let screen_number = NSString::from_str("NSScreenNumber");
            for index in 0..count {
                let screen: Retained<AnyObject> = msg_send![&*screens, objectAtIndex: index];
                let description: Retained<AnyObject> = msg_send![&*screen, deviceDescription];
                let number: Option<Retained<AnyObject>> =
                    msg_send![&*description, objectForKey: &*screen_number];
                let Some(number) = number else { continue };
                let display: u32 = msg_send![&*number, unsignedIntValue];
                let name: Retained<NSString> = msg_send![&*screen, localizedName];
                let detail = name.to_string();
                let detail = (!detail.is_empty()).then_some(detail);
                let label = screen_label(index);
                add_video(
                    &mut devices,
                    label.clone(),
                    detail.clone(),
                    Video::Screen {
                        display,
                        cursor: true,
                    },
                    microphone,
                );
                add_video(
                    &mut devices,
                    trf("{0} (without cursor)", &[&label]),
                    detail,
                    Video::Screen {
                        display,
                        cursor: false,
                    },
                    microphone,
                );
            }
            devices.extend(microphones.into_iter().map(|(id, name)| Device {
                label: name,
                detail: None,
                inputs: Inputs {
                    video: None,
                    audio: Some(id),
                },
            }));
            devices
        }
    })
}

fn device_id(device: &AnyObject) -> Option<String> {
    // SAFETY: callers supply an AVCaptureDevice, and uniqueID is an NSString.
    let id: Option<Retained<NSString>> = unsafe { msg_send![device, uniqueID] };
    id.map(|id| id.to_string())
}

fn av_devices(media_type: &str) -> Vec<(String, String)> {
    let types: &[&CStr] = if media_type == "vide" {
        &[
            c"AVCaptureDeviceTypeBuiltInWideAngleCamera",
            c"AVCaptureDeviceTypeExternalUnknown", // Same type as External on macOS 14+.
            c"AVCaptureDeviceTypeContinuityCamera",
            c"AVCaptureDeviceTypeDeskViewCamera",
        ]
    } else {
        &[c"AVCaptureDeviceTypeBuiltInMicrophone"] // Same type as Microphone on macOS 14+.
    };
    // SAFETY: these are AVFoundation's NSString constants. Look them up
    // dynamically so newer device types can be listed on supporting systems
    // without raising the app's deployment target.
    unsafe {
        let types: Vec<*const NSString> = types
            .iter()
            .filter_map(|symbol| {
                let slot = libc::dlsym(libc::RTLD_DEFAULT, symbol.as_ptr());
                (!slot.is_null()).then(|| *slot.cast::<*const NSString>())
            })
            .collect();
        let array: Retained<AnyObject> = msg_send![class!(NSArray),
            arrayWithObjects: types.as_ptr(), count: types.len()];
        let media_type = NSString::from_str(media_type);
        let discovery: Retained<AnyObject> = msg_send![class!(AVCaptureDeviceDiscoverySession),
            discoverySessionWithDeviceTypes: &*array, mediaType: &*media_type, position: 0isize];
        let devices: Retained<AnyObject> = msg_send![&*discovery, devices];
        let count: usize = msg_send![&*devices, count];
        (0..count)
            .filter_map(|i| {
                let device: Retained<AnyObject> = msg_send![&*devices, objectAtIndex: i];
                let name: Retained<NSString> = msg_send![&*device, localizedName];
                Some((device_id(&device)?, name.to_string()))
            })
            .collect()
    }
}

static SESSIONS: Mutex<BTreeMap<String, Weak<CaptureStream>>> = Mutex::new(BTreeMap::new());

/// Both mpv instances read the same session without reopening the device.
pub(crate) fn opener() -> Arc<StreamOpener> {
    Arc::new(|url| {
        let stream = SESSIONS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(url)
            .and_then(Weak::upgrade)
            .ok_or(io::ErrorKind::NotFound)?;
        Ok(stream.subscribe())
    })
}

pub(crate) struct Session {
    url: String,
    native: Retained<AnyObject>,
    outputs: Vec<Retained<AnyObject>>,
    observer: Retained<AnyObject>,
    delegate: Retained<SampleDelegate>,
    queue: Queue,
}

impl Session {
    pub(crate) fn start(url: &str, device: Device) -> Result<Self> {
        let inputs = device.inputs;
        let screen = matches!(inputs.video, Some(Video::Screen { .. }));
        let video = inputs.video.is_some();
        let audio = inputs.audio.is_some();
        let stream = Arc::new(CaptureStream::new(
            video,
            audio,
            screen.then_some(SCREEN_FPS),
        ));
        let queue = Queue::new().context(unavailable())?;
        let delegate = SampleDelegate::new(stream.clone());
        // SAFETY: the capture actor owns and configures the session on this
        // worker. The delegate/queue stay alive through stop and detachment.
        autoreleasepool(|_| unsafe {
            let native: Retained<AnyObject> = msg_send![class!(AVCaptureSession), new];
            if let Some(video) = inputs.video {
                let input = match video {
                    Video::Screen { display, cursor } => {
                        let input: Option<Retained<AnyObject>> = msg_send![
                            msg_send![class!(AVCaptureScreenInput), alloc],
                            initWithDisplayID: display
                        ];
                        let input = input.context(unavailable())?;
                        let _: () = msg_send![&*input, setMinFrameDuration: CMTime {
                            value: 1, timescale: SCREEN_FPS as i32, flags: 1, epoch: 0,
                        }];
                        let _: () = msg_send![&*input, setCapturesCursor: Bool::new(cursor)];
                        input
                    }
                    Video::Camera(id) => device_input(&id)?,
                };
                add_input(&native, &input)?;
            }
            if let Some(id) = inputs.audio {
                let input = device_input(&id)?;
                add_input(&native, &input)?;
            }
            let mut outputs = Vec::new();
            if video {
                let output: Retained<AnyObject> = msg_send![class!(AVCaptureVideoDataOutput), new];
                let pixel_format: Retained<AnyObject> =
                    msg_send![class!(NSNumber), numberWithUnsignedInt: NV12_VIDEO_RANGE];
                let settings = dictionary(&[(&*kCVPixelBufferPixelFormatTypeKey, &pixel_format)]);
                let _: () = msg_send![&*output, setVideoSettings: &*settings];
                let _: () = msg_send![&*output, setAlwaysDiscardsLateVideoFrames: Bool::YES];
                add_output(&native, &output)?;
                outputs.push(output);
            }
            if audio {
                let output: Retained<AnyObject> = msg_send![class!(AVCaptureAudioDataOutput), new];
                let pcm: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithUnsignedInt: u32::from_be_bytes(*b"lpcm")];
                let bits: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithInt: 16i32];
                let no: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithBool: Bool::NO];
                let settings = dictionary(&[
                    (&*AVFormatIDKey, &pcm),
                    (&*AVLinearPCMBitDepthKey, &bits),
                    (&*AVLinearPCMIsFloatKey, &no),
                    (&*AVLinearPCMIsBigEndianKey, &no),
                    (&*AVLinearPCMIsNonInterleaved, &no),
                ]);
                let _: () = msg_send![&*output, setAudioSettings: &*settings];
                add_output(&native, &output)?;
                outputs.push(output);
            }
            for output in &outputs {
                let _: () = msg_send![&**output,
                    setSampleBufferDelegate: &*delegate, queue: queue.0.as_ptr().cast::<AnyObject>()];
            }
            let notify_stream = stream.clone();
            let on_error = RcBlock::new(move |notification: &AnyObject| {
                let info: Option<Retained<AnyObject>> = msg_send![notification, userInfo];
                let detail = info.and_then(|info| {
                    let error: Option<Retained<AnyObject>> =
                        msg_send![&*info, objectForKey: AVCaptureSessionErrorKey];
                    error.map(|error| description(&error))
                });
                notify_stream.close(Some(detail.unwrap_or_else(|| unavailable().to_owned())));
            });
            let center: Retained<AnyObject> =
                msg_send![class!(NSNotificationCenter), defaultCenter];
            let observer: Retained<AnyObject> = msg_send![&*center,
                addObserverForName: AVCaptureSessionRuntimeErrorNotification,
                object: &*native, queue: ptr::null::<AnyObject>(), usingBlock: &*on_error];
            let session = Self {
                url: url.to_owned(),
                native,
                outputs,
                observer,
                delegate,
                queue,
            };
            let _: () = msg_send![&*session.native, startRunning];
            let running: Bool = msg_send![&*session.native, isRunning];
            ensure!(
                running.as_bool(),
                stream.failure().unwrap_or_else(|| unavailable().to_owned())
            );
            SESSIONS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(url.to_owned(), Arc::downgrade(&stream));
            Ok(session)
        })
    }

    pub(crate) fn failure(&self) -> Option<String> {
        self.delegate.ivars().failure()
    }

    fn finish(&self) {
        self.delegate.ivars().close(None);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        SESSIONS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.url);
        self.finish();
        // SAFETY: created on this worker. Drain queued delegate calls before
        // releasing the delegate. The callback queue never calls stopRunning.
        autoreleasepool(|_| unsafe {
            let center: Retained<AnyObject> =
                msg_send![class!(NSNotificationCenter), defaultCenter];
            let _: () = msg_send![&*center, removeObserver: &*self.observer];
            let _: () = msg_send![&*self.native, stopRunning];
            for output in &self.outputs {
                let _: () = msg_send![&**output, setSampleBufferDelegate: ptr::null::<AnyObject>(),
                    queue: ptr::null::<AnyObject>()];
            }
            dispatch_sync_f(self.queue.0.as_ptr(), ptr::null_mut(), drained);
        });
    }
}

extern "C" fn drained(_: *mut c_void) {}

unsafe fn device_input(id: &str) -> Result<Retained<AnyObject>> {
    let id = NSString::from_str(id);
    // SAFETY: id is scoped to these calls and error is an NSError out pointer.
    unsafe {
        let device: Option<Retained<AnyObject>> =
            msg_send![class!(AVCaptureDevice), deviceWithUniqueID: &*id];
        let device = device.context(unavailable())?;
        let mut error: *mut AnyObject = ptr::null_mut();
        let input: Option<Retained<AnyObject>> = msg_send![class!(AVCaptureDeviceInput), deviceInputWithDevice: &*device, error: &mut error];
        input.ok_or_else(|| {
            anyhow!(
                error
                    .as_ref()
                    .map_or_else(|| unavailable().to_owned(), description)
            )
        })
    }
}

unsafe fn add_input(session: &AnyObject, input: &AnyObject) -> Result<()> {
    // SAFETY: called with an AVCaptureSession/input, checked before adding.
    unsafe {
        let supported: Bool = msg_send![session, canAddInput: input];
        ensure!(supported.as_bool(), unavailable());
        let _: () = msg_send![session, addInput: input];
    }
    Ok(())
}

unsafe fn add_output(session: &AnyObject, output: &AnyObject) -> Result<()> {
    // SAFETY: called with an AVCaptureSession/output, checked before adding.
    unsafe {
        let supported: Bool = msg_send![session, canAddOutput: output];
        ensure!(supported.as_bool(), unavailable());
        let _: () = msg_send![session, addOutput: output];
    }
    Ok(())
}

unsafe fn dictionary(pairs: &[(&NSString, &AnyObject)]) -> Retained<AnyObject> {
    let keys: Vec<*const NSString> = pairs.iter().map(|&(key, _)| ptr::from_ref(key)).collect();
    let objects: Vec<*const AnyObject> = pairs
        .iter()
        .map(|&(_, value)| ptr::from_ref(value))
        .collect();
    // SAFETY: equally sized arrays of live Objective-C objects.
    unsafe {
        msg_send![class!(NSDictionary), dictionaryWithObjects: objects.as_ptr(),
        forKeys: keys.as_ptr(), count: pairs.len()]
    }
}

fn description(error: &AnyObject) -> String {
    // SAFETY: callers pass an NSError from AVFoundation.
    let detail: Retained<NSString> = unsafe { msg_send![error, localizedDescription] };
    detail.to_string()
}

struct Queue(NonNull<c_void>);

impl Queue {
    fn new() -> Option<Self> {
        // SAFETY: a null attribute makes a serial queue.
        NonNull::new(unsafe { dispatch_queue_create(c"app.Flick.capture".as_ptr(), ptr::null()) })
            .map(Self)
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        // SAFETY: balances ownership from dispatch_queue_create.
        unsafe {
            dispatch_release(self.0.as_ptr());
        }
    }
}

define_class!(
    // SAFETY: NSObject is subclassable. The delegate's state is shared
    // between its serial callback queue and the actor through CaptureStream.
    #[unsafe(super(NSObject))]
    #[name = "FlickCaptureSampleDelegate"]
    #[ivars = Arc<CaptureStream>]
    struct SampleDelegate;

    impl SampleDelegate {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn sample(&self, _output: &AnyObject, buffer: *const c_void, _connection: &AnyObject) {
            // SAFETY: AVFoundation keeps this CMSampleBuffer and its
            // contents live until the delegate returns.
            if let Some((format, pts, bytes)) = unsafe { sample(buffer) } {
                self.ivars().push(format, pts, bytes);
            }
        }
    }
);

impl SampleDelegate {
    fn new(stream: Arc<CaptureStream>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(stream);
        // SAFETY: standard NSObject initialization.
        unsafe { msg_send![super(this), init] }
    }
}

unsafe fn sample(buffer: *const c_void) -> Option<(Format, i64, Vec<u8>)> {
    // SAFETY: the delegate guarantees that buffer lives for this call.
    unsafe {
        let pts = CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(buffer));
        if !pts.is_finite() {
            return None;
        }
        let image = CMSampleBufferGetImageBuffer(buffer);
        let (format, bytes) = if image.is_null() {
            pcm_sample(buffer)?
        } else {
            video_sample(image)?
        };
        Some((format, (pts * 1000.).round() as i64, bytes))
    }
}

unsafe fn video_sample(image: *const c_void) -> Option<(Format, Vec<u8>)> {
    const READ_ONLY: u64 = 1;
    struct Lock(*const c_void);
    impl Drop for Lock {
        fn drop(&mut self) {
            // SAFETY: balances a successful lock of this pixel buffer.
            unsafe {
                CVPixelBufferUnlockBaseAddress(self.0, READ_ONLY);
            }
        }
    }
    // SAFETY: the delegate's CVPixelBuffer remains alive; the plane base
    // addresses are read only while locked and never escape this function.
    unsafe {
        if CVPixelBufferGetPixelFormatType(image) != NV12_VIDEO_RANGE
            || CVPixelBufferGetPlaneCount(image) != 2
            || CVPixelBufferLockBaseAddress(image, READ_ONLY) != 0
        {
            return None;
        }
        let _lock = Lock(image);
        let width = CVPixelBufferGetWidthOfPlane(image, 0);
        let height = CVPixelBufferGetHeightOfPlane(image, 0);
        let chroma_width = CVPixelBufferGetWidthOfPlane(image, 1) * 2;
        let chroma_height = CVPixelBufferGetHeightOfPlane(image, 1);
        let mut frame = Vec::with_capacity(width * height + chroma_width * chroma_height);
        for (plane, width, height) in [(0, width, height), (1, chroma_width, chroma_height)] {
            let base = CVPixelBufferGetBaseAddressOfPlane(image, plane).cast::<u8>();
            let stride = CVPixelBufferGetBytesPerRowOfPlane(image, plane);
            if base.is_null() || stride < width {
                return None;
            }
            if stride == width {
                frame.extend_from_slice(std::slice::from_raw_parts(base, width * height));
            } else {
                for row in 0..height {
                    frame.extend_from_slice(std::slice::from_raw_parts(
                        base.add(row * stride),
                        width,
                    ));
                }
            }
        }
        Some((Format::Nv12 { width, height }, frame))
    }
}

unsafe fn pcm_sample(buffer: *const c_void) -> Option<(Format, Vec<u8>)> {
    // SAFETY: all borrowed objects are owned by the delegate's sample buffer.
    unsafe {
        let format = CMSampleBufferGetFormatDescription(buffer);
        if format.is_null() {
            return None;
        }
        let pcm = CMAudioFormatDescriptionGetStreamBasicDescription(format).as_ref()?;
        let valid = pcm.format == u32::from_be_bytes(*b"lpcm") && pcm.bits_per_channel == 16
            && (pcm.flags & 4 != 0) // kAudioFormatFlagIsSignedInteger
            && (pcm.flags & (1 | 2 | 32) == 0) // float, big-endian, or non-interleaved
            && pcm.bytes_per_frame == pcm.channels * 2 && pcm.channels > 0;
        let data = CMSampleBufferGetDataBuffer(buffer);
        if !valid || data.is_null() {
            return None;
        }
        let len = CMBlockBufferGetDataLength(data);
        let mut bytes = vec![0; len];
        if CMBlockBufferCopyDataBytes(data, 0, len, bytes.as_mut_ptr().cast()) != 0 {
            return None;
        }
        Some((
            Format::Pcm {
                rate: pcm.rate.round() as u32,
                channels: pcm.channels,
            },
            bytes,
        ))
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CMTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

// SAFETY: CMTime uses the CoreMedia C layout and encoding.
unsafe impl Encode for CMTime {
    const ENCODING: Encoding = Encoding::Struct(
        "?",
        &[i64::ENCODING, i32::ENCODING, u32::ENCODING, i64::ENCODING],
    );
}

#[repr(C)]
struct AudioStreamBasicDescription {
    rate: f64,
    format: u32,
    flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels: u32,
    bits_per_channel: u32,
    reserved: u32,
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    static AVCaptureSessionRuntimeErrorNotification: *const NSString;
    static AVCaptureSessionErrorKey: *const NSString;
}

#[link(name = "AVFAudio", kind = "framework")]
unsafe extern "C" {
    static AVFormatIDKey: *const NSString;
    static AVLinearPCMBitDepthKey: *const NSString;
    static AVLinearPCMIsFloatKey: *const NSString;
    static AVLinearPCMIsBigEndianKey: *const NSString;
    static AVLinearPCMIsNonInterleaved: *const NSString;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    fn CMSampleBufferGetPresentationTimeStamp(buffer: *const c_void) -> CMTime;
    fn CMTimeGetSeconds(time: CMTime) -> f64;
    fn CMSampleBufferGetImageBuffer(buffer: *const c_void) -> *const c_void;
    fn CMSampleBufferGetFormatDescription(buffer: *const c_void) -> *const c_void;
    fn CMAudioFormatDescriptionGetStreamBasicDescription(
        format: *const c_void,
    ) -> *const AudioStreamBasicDescription;
    fn CMSampleBufferGetDataBuffer(buffer: *const c_void) -> *const c_void;
    fn CMBlockBufferGetDataLength(buffer: *const c_void) -> usize;
    fn CMBlockBufferCopyDataBytes(
        buffer: *const c_void,
        offset: usize,
        length: usize,
        destination: *mut c_void,
    ) -> i32;
}

#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: *const NSString;
    fn CVPixelBufferGetPixelFormatType(image: *const c_void) -> u32;
    fn CVPixelBufferGetPlaneCount(image: *const c_void) -> usize;
    fn CVPixelBufferLockBaseAddress(image: *const c_void, flags: u64) -> i32;
    fn CVPixelBufferUnlockBaseAddress(image: *const c_void, flags: u64) -> i32;
    fn CVPixelBufferGetBaseAddressOfPlane(image: *const c_void, plane: usize) -> *const c_void;
    fn CVPixelBufferGetWidthOfPlane(image: *const c_void, plane: usize) -> usize;
    fn CVPixelBufferGetHeightOfPlane(image: *const c_void, plane: usize) -> usize;
    fn CVPixelBufferGetBytesPerRowOfPlane(image: *const c_void, plane: usize) -> usize;
}

unsafe extern "C" {
    fn dispatch_queue_create(
        label: *const std::ffi::c_char,
        attributes: *const c_void,
    ) -> *mut c_void;
    fn dispatch_release(object: *mut c_void);
    fn dispatch_sync_f(queue: *mut c_void, context: *mut c_void, work: extern "C" fn(*mut c_void));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_names_and_ids_survive_selection() {
        let mic = ("USB:1/+ %".to_owned(), "Studio Mic".to_owned());
        let mut devices = Vec::new();
        let label = screen_label(0);
        assert_eq!(label, trf("Capture screen {0}", &[&0]));
        add_video(
            &mut devices,
            label.clone(),
            Some("Studio Display".into()),
            Video::Screen {
                display: 101,
                cursor: false,
            },
            Some(&mic),
        );
        add_video(
            &mut devices,
            "Front Camera".into(),
            None,
            Video::Camera("video#=1".into()),
            None,
        );
        assert_eq!(devices[0].label, label);
        assert_eq!(devices[0].detail.as_deref(), Some("Studio Display"));
        assert_eq!(devices[1].label, format!("{label} + Studio Mic"));
        assert_eq!(devices[2].label, "Front Camera");
        assert_eq!(
            devices[0].inputs.video,
            Some(Video::Screen {
                display: 101,
                cursor: false
            })
        );
        assert_eq!(devices[0].inputs.audio, None);
        assert_eq!(devices[1].inputs.audio.as_deref(), Some("USB:1/+ %"));
        assert_eq!(
            devices[2].inputs.video,
            Some(Video::Camera("video#=1".into()))
        );
        assert_ne!(session_url(), session_url());
    }
}
