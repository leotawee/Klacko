//! Default-output AudioUnit. The render callback runs the klacko-core mixer directly,
//! so the audio thread never takes a lock, allocates, logs or panics.

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::Ordering;

use crate::ffi::*;
use crate::{GAIN, Shared};

const OUT_RATE: u32 = 44_100;
const IO_FRAMES: u32 = 256;
const SCOPE_GLOBAL: u32 = 0;
const SCOPE_INPUT: u32 = 1;
const PROP_STREAM_FORMAT: u32 = 8;
const PROP_RENDER_CALLBACK: u32 = 23;
const PROP_IS_RUNNING: u32 = 2001;
const PROP_BUFFER_FRAME_SIZE: u32 = fourcc(b"fsiz");
/// kAudioFormatFlagsNativeFloatPacked: IsFloat | IsPacked.
const FORMAT_FLAGS_FLOAT_PACKED: u32 = 9;

/// Owns one started-or-stopped output unit. Dropping it stops, uninitializes and disposes it,
/// so the render callback can no longer run once this value is gone.
pub struct Output {
    unit: AudioUnit,
}

impl Output {
    /// Opens the default output with a float stereo format at 44.1 kHz. `shared` must outlive
    /// the returned `Output`: its address is handed to the render callback.
    pub fn open(shared: &Shared) -> Option<Output> {
        let desc = AudioComponentDescription {
            component_type: fourcc(b"auou"),
            component_sub_type: fourcc(b"def "),
            component_manufacturer: fourcc(b"appl"),
            component_flags: 0,
            component_flags_mask: 0,
        };
        // SAFETY: `desc` is valid for the call; a NULL start asks for the first match.
        let component = unsafe { AudioComponentFindNext(ptr::null_mut(), &desc) };
        if component.is_null() {
            return None;
        }
        let mut unit: AudioUnit = ptr::null_mut();
        // SAFETY: `unit` is a valid out-pointer for the call.
        if unsafe { AudioComponentInstanceNew(component, &mut unit) } != 0 || unit.is_null() {
            return None;
        }
        let asbd = AudioStreamBasicDescription {
            sample_rate: f64::from(OUT_RATE),
            format_id: fourcc(b"lpcm"),
            format_flags: FORMAT_FLAGS_FLOAT_PACKED,
            bytes_per_packet: 8,
            frames_per_packet: 1,
            bytes_per_frame: 8,
            channels_per_frame: 2,
            bits_per_channel: 32,
            reserved: 0,
        };
        let callback = RenderCallbackStruct {
            input_proc: render,
            input_proc_ref_con: (shared as *const Shared).cast_mut().cast::<c_void>(),
        };
        let ready = set_prop(unit, PROP_STREAM_FORMAT, SCOPE_INPUT, &asbd) == 0
            && set_prop(unit, PROP_RENDER_CALLBACK, SCOPE_INPUT, &callback) == 0
            // SAFETY: the unit was created above and is not yet initialized.
            && unsafe { AudioUnitInitialize(unit) } == 0;
        if !ready {
            dispose(unit);
            return None;
        }
        // Best effort: a device that refuses 256 frames keeps its default.
        let frames = IO_FRAMES;
        set_prop(unit, PROP_BUFFER_FRAME_SIZE, SCOPE_GLOBAL, &frames);
        Some(Output { unit })
    }

    /// Starts IO. Returns false when CoreAudio refuses.
    pub fn start(&self) -> bool {
        // SAFETY: `self.unit` is an initialized unit owned by this value.
        unsafe { AudioOutputUnitStart(self.unit) == 0 }
    }

    pub fn stop(&self) {
        // SAFETY: `self.unit` is an initialized unit owned by this value.
        unsafe {
            AudioOutputUnitStop(self.unit);
        }
    }

    pub fn running(&self) -> bool {
        let mut value: u32 = 0;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: `value` and `size` are valid for the call and describe a u32.
        let status = unsafe {
            AudioUnitGetProperty(
                self.unit,
                PROP_IS_RUNNING,
                SCOPE_GLOBAL,
                0,
                (&raw mut value).cast(),
                &raw mut size,
            )
        };
        status == 0 && value != 0
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        // Stop, uninitialize, then dispose, in that order.
        self.stop();
        // SAFETY: the unit was initialized in `open` and is disposed exactly once, here.
        unsafe {
            AudioUnitUninitialize(self.unit);
        }
        dispose(self.unit);
    }
}

fn set_prop<T>(unit: AudioUnit, property: u32, scope: u32, value: &T) -> i32 {
    // SAFETY: `value` points to a live `T` for the whole call and the size matches it.
    unsafe {
        AudioUnitSetProperty(
            unit,
            property,
            scope,
            0,
            (value as *const T).cast(),
            size_of::<T>() as u32,
        )
    }
}

fn dispose(unit: AudioUnit) {
    // SAFETY: `unit` came from AudioComponentInstanceNew and is not used after this call.
    unsafe {
        AudioComponentInstanceDispose(unit);
    }
}

/// Render callback on CoreAudio's thread. `refcon` is the `Shared` pointer given in `open`.
extern "C" fn render(
    refcon: *mut c_void,
    _flags: *mut u32,
    _timestamp: *const c_void,
    _bus: u32,
    _frames: u32,
    io: *mut AudioBufferList,
) -> i32 {
    if io.is_null() {
        return 0;
    }
    // SAFETY: refcon is the `Shared` allocation kept alive until `Output` is dropped.
    let shared = unsafe { &*refcon.cast::<Shared>() };
    // SAFETY: CoreAudio passes a valid buffer list for the duration of this call.
    let buffer = unsafe { (*io).buffer0 };
    if buffer.data.is_null() {
        return 0;
    }
    let samples = (buffer.byte_size as usize / size_of::<f32>()) & !1;
    // SAFETY: CoreAudio owns `byte_size` bytes at `data` for this call; they hold f32 frames.
    let out = unsafe { std::slice::from_raw_parts_mut(buffer.data.cast::<f32>(), samples) };
    let gain = f32::from_bits(GAIN.load(Ordering::Relaxed));
    shared.mixer.render_f32(&shared.pack, gain, OUT_RATE, out);
    0
}
