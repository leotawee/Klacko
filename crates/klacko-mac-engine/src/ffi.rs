//! Hand-written bindings for the few macOS C APIs this crate calls.
//! Declarations mirror the SDK headers; each block names the framework it links.

use std::ffi::{c_char, c_void};
use std::mem::{offset_of, size_of};

/// Any Core Foundation or Mach-port object pointer.
pub type CFRef = *mut c_void;
pub type AudioUnit = *mut c_void;
pub type AudioComponent = *mut c_void;
pub type RenderProc =
    extern "C" fn(*mut c_void, *mut u32, *const c_void, u32, u32, *mut AudioBufferList) -> i32;
pub type TapCallback = extern "C" fn(*mut c_void, u32, CFRef, *mut c_void) -> CFRef;
pub type TimerCallback = extern "C" fn(CFRef, *mut c_void);

pub const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
/// `kCFNumberFloat64Type`. Its type, `CFNumberType`, is a `CFIndex`.
pub const CF_NUMBER_FLOAT64: isize = 6;

/// Four-character code as a big-endian u32 (how CoreAudio spells type and property IDs).
pub const fn fourcc(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

#[repr(C)]
pub struct AudioComponentDescription {
    pub component_type: u32,
    pub component_sub_type: u32,
    pub component_manufacturer: u32,
    pub component_flags: u32,
    pub component_flags_mask: u32,
}

#[repr(C)]
pub struct AudioStreamBasicDescription {
    pub sample_rate: f64,
    pub format_id: u32,
    pub format_flags: u32,
    pub bytes_per_packet: u32,
    pub frames_per_packet: u32,
    pub bytes_per_frame: u32,
    pub channels_per_frame: u32,
    pub bits_per_channel: u32,
    pub reserved: u32,
}

#[repr(C)]
pub struct RenderCallbackStruct {
    pub input_proc: RenderProc,
    pub input_proc_ref_con: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AudioBuffer {
    pub number_channels: u32,
    pub byte_size: u32,
    pub data: *mut c_void,
}

/// Only `buffer0` is used: the output unit is stereo interleaved, so CoreAudio supplies one buffer.
#[repr(C)]
pub struct AudioBufferList {
    pub number_buffers: u32,
    pub buffer0: AudioBuffer,
}

// Layouts checked against the SDK headers. Sizes and offsets assume the 64-bit ABI.
const _: () = {
    assert!(size_of::<AudioComponentDescription>() == 20);
    assert!(offset_of!(AudioComponentDescription, component_flags) == 12);
    assert!(size_of::<AudioStreamBasicDescription>() == 40);
    assert!(offset_of!(AudioStreamBasicDescription, sample_rate) == 0);
    assert!(offset_of!(AudioStreamBasicDescription, format_id) == 8);
    assert!(offset_of!(AudioStreamBasicDescription, bits_per_channel) == 32);
    assert!(offset_of!(AudioStreamBasicDescription, reserved) == 36);
    assert!(size_of::<RenderCallbackStruct>() == 16);
    assert!(offset_of!(RenderCallbackStruct, input_proc_ref_con) == 8);
    assert!(size_of::<AudioBuffer>() == 16);
    assert!(offset_of!(AudioBuffer, data) == 8);
    assert!(size_of::<AudioBufferList>() == 24);
    assert!(offset_of!(AudioBufferList, buffer0) == 8);
};

#[link(name = "CoreFoundation", kind = "framework")]
#[allow(non_upper_case_globals)]
unsafe extern "C" {
    pub static kCFRunLoopCommonModes: CFRef;
    pub static kCFRunLoopDefaultMode: CFRef;
    pub fn CFRelease(cf: CFRef);
    pub fn CFGetTypeID(cf: CFRef) -> usize;
    pub fn CFStringCreateWithCString(alloc: CFRef, s: *const c_char, encoding: u32) -> CFRef;
    pub fn CFStringGetCString(s: CFRef, buf: *mut c_char, len: isize, encoding: u32) -> u8;
    pub fn CFStringGetTypeID() -> usize;
    pub fn CFNumberGetValue(n: CFRef, ty: isize, out: *mut c_void) -> u8;
    pub fn CFNumberGetTypeID() -> usize;
    pub fn CFPreferencesCopyAppValue(key: CFRef, app: CFRef) -> CFRef;
    pub fn CFPreferencesAppSynchronize(app: CFRef) -> u8;
    pub fn CFAbsoluteTimeGetCurrent() -> f64;
    pub fn CFRunLoopGetMain() -> CFRef;
    pub fn CFRunLoopAddSource(rl: CFRef, src: CFRef, mode: CFRef);
    pub fn CFRunLoopRemoveSource(rl: CFRef, src: CFRef, mode: CFRef);
    pub fn CFRunLoopAddTimer(rl: CFRef, timer: CFRef, mode: CFRef);
    pub fn CFRunLoopRemoveTimer(rl: CFRef, timer: CFRef, mode: CFRef);
    pub fn CFRunLoopTimerCreate(
        alloc: CFRef,
        fire_date: f64,
        interval: f64,
        flags: usize,
        order: isize,
        callout: TimerCallback,
        context: *mut c_void,
    ) -> CFRef;
    pub fn CFRunLoopTimerInvalidate(timer: CFRef);
    pub fn CFRunLoopRunInMode(mode: CFRef, seconds: f64, return_after_source: u8) -> i32;
    pub fn CFMachPortCreateRunLoopSource(alloc: CFRef, port: CFRef, order: isize) -> CFRef;
    pub fn CFMachPortInvalidate(port: CFRef);
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    pub fn AXIsProcessTrusted() -> u8;
    pub fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: TapCallback,
        user_info: *mut c_void,
    ) -> CFRef;
    pub fn CGEventTapEnable(tap: CFRef, enable: bool);
    pub fn CGEventTapIsEnabled(tap: CFRef) -> bool;
    pub fn CGEventGetFlags(event: CFRef) -> u64;
    pub fn CGEventGetIntegerValueField(event: CFRef, field: u32) -> i64;
}

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    pub fn AudioComponentFindNext(
        component: AudioComponent,
        desc: *const AudioComponentDescription,
    ) -> AudioComponent;
    pub fn AudioComponentInstanceNew(component: AudioComponent, out: *mut AudioUnit) -> i32;
    pub fn AudioComponentInstanceDispose(unit: AudioUnit) -> i32;
    pub fn AudioUnitSetProperty(
        unit: AudioUnit,
        property: u32,
        scope: u32,
        element: u32,
        data: *const c_void,
        size: u32,
    ) -> i32;
    pub fn AudioUnitGetProperty(
        unit: AudioUnit,
        property: u32,
        scope: u32,
        element: u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> i32;
    pub fn AudioUnitInitialize(unit: AudioUnit) -> i32;
    pub fn AudioUnitUninitialize(unit: AudioUnit) -> i32;
    pub fn AudioOutputUnitStart(unit: AudioUnit) -> i32;
    pub fn AudioOutputUnitStop(unit: AudioUnit) -> i32;
}

unsafe extern "C" {
    /// libSystem; uniform random in `[0, upper_bound)`, no pointers involved.
    pub fn arc4random_uniform(upper_bound: u32) -> u32;
}
