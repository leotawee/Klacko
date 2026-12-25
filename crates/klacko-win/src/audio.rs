//! XAudio2 output: one engine, a mastering voice in the GameEffects
//! category, and 32 source voices that each play one decoded sound. A lost device is reported
//! through WM_AUDIO_LOST, never handled inside the keyboard hook: the engine is closed later, by the
//! window thread.

use std::ffi::c_void;

use klacko_core::mixer::VOICES;
use klacko_core::wav::Pcm;
use windows::Win32::Media::Audio::XAudio2::{
    IXAudio2, IXAudio2MasteringVoice, IXAudio2SourceVoice, XAUDIO2_BUFFER, XAUDIO2_COMMIT_NOW,
    XAUDIO2_DEFAULT_FREQ_RATIO, XAUDIO2_DEFAULT_PROCESSOR, XAUDIO2_END_OF_STREAM,
    XAUDIO2_VOICE_NOSAMPLESPLAYED, XAUDIO2_VOICE_STATE,
};
use windows::Win32::Media::Audio::{
    AudioCategory_GameEffects, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, eConsole,
    eRender,
};
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::core::{Interface, PCWSTR};

use crate::app::{self, WM_AUDIO_LOST};
use crate::win::post;

// Binds XAudio2Create from xaudio2_8.dll directly, with the signature
// HRESULT XAudio2Create(IXAudio2**, UINT32, XAUDIO2_PROCESSOR). The windows crate binds
// XAudio2CreateWithVersionInfo instead, which is not the export this binary has always used.
#[link(name = "xaudio2_8", kind = "raw-dylib")]
unsafe extern "system" {
    fn XAudio2Create(
        ppxaudio2: *mut *mut c_void,
        flags: u32,
        xaudio2processor: u32,
    ) -> windows::core::HRESULT;
}

/// An open engine. Dropping it releases the engine, which destroys its voices.
pub struct Audio {
    _engine: IXAudio2,
    _master: IXAudio2MasteringVoice,
    voices: Vec<IXAudio2SourceVoice>,
}

/// Outcome of asking for one sound to be played.
pub enum Played {
    Yes,
    /// Every voice is still busy: the sound is dropped rather than played late.
    Busy,
    /// The engine refused the buffer, usually because its device went away.
    Lost,
}

/// The id of the output Windows currently plays on, cut to 127 characters; empty when there is none.
pub fn default_device() -> String {
    // SAFETY: the class and interface are the documented MMDevice pair; the wrappers release the COM objects.
    let text = unsafe {
        let Ok(devices) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return String::new();
        };
        let Ok(output) = devices.GetDefaultAudioEndpoint(eRender, eConsole) else {
            return String::new();
        };
        let Ok(id) = output.GetId() else {
            return String::new();
        };
        let text = id.to_string().unwrap_or_default();
        CoTaskMemFree(Some(id.0 as *const c_void));
        text
    };
    let units: Vec<u16> = text.encode_utf16().take(127).collect();
    String::from_utf16_lossy(&units)
}

/// Opens the engine, its mastering voice and 32 source voices. On failure everything created so far
/// is dropped with the returned None.
fn open_engine() -> Option<Audio> {
    let mut raw: *mut c_void = std::ptr::null_mut();
    // SAFETY: `raw` is a live out-pointer; XAudio2Create writes one owned IXAudio2 reference on success.
    if unsafe { XAudio2Create(&mut raw, 0, XAUDIO2_DEFAULT_PROCESSOR) }.is_err() {
        return None;
    }
    // SAFETY: on success `raw` is an owned IXAudio2 reference, which from_raw takes over without an extra AddRef.
    let engine = unsafe { IXAudio2::from_raw(raw) };

    let mut master: Option<IXAudio2MasteringVoice> = None;
    // SAFETY: `master` receives the voice on success; a null device id selects the default endpoint.
    unsafe {
        engine.CreateMasteringVoice(
            &mut master,
            0,
            0,
            0,
            PCWSTR::null(),
            None,
            AudioCategory_GameEffects,
        )
    }
    .ok()?;

    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
        nChannels: 2,
        nSamplesPerSec: 44100,
        nAvgBytesPerSec: 44100 * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    let mut voices = Vec::with_capacity(VOICES);
    for _ in 0..VOICES {
        let mut voice: Option<IXAudio2SourceVoice> = None;
        // SAFETY: `format` is alive for the call; no callback or send list is used.
        unsafe {
            engine.CreateSourceVoice(
                &mut voice,
                &format,
                0,
                XAUDIO2_DEFAULT_FREQ_RATIO,
                None,
                None,
                None,
            )
        }
        .ok()?;
        let voice = voice?;
        // SAFETY: the voice was just created on this engine.
        unsafe { voice.Start(0, XAUDIO2_COMMIT_NOW) }.ok()?;
        voices.push(voice);
    }
    Some(Audio {
        _engine: engine,
        _master: master?,
        voices,
    })
}

/// Opens audio on the current default device, remembering which device that was.
pub fn audio_open() -> bool {
    let device = default_device();
    let opened = open_engine();
    let ok = opened.is_some();
    app::with(|a| {
        *a.device.borrow_mut() = device;
        *a.audio.borrow_mut() = opened;
    });
    ok
}

/// Closes audio. The sounds stay loaded. Voices must stop reading before a pack is unloaded.
pub fn audio_close() {
    // The old engine is dropped after the borrow ends, so nothing else sees a half-closed state.
    let old = app::with(|a| a.audio.borrow_mut().take());
    drop(old);
}

/// Applies the current volume to every voice; what is already ringing changes too.
pub fn apply_volume() {
    app::with(|a| {
        let audio = a.audio.borrow();
        let Some(audio) = audio.as_ref() else { return };
        let level = a.volume.get() as f32 / 100.0;
        for voice in &audio.voices {
            // SAFETY: the voice belongs to the open engine.
            let _ = unsafe { voice.SetVolume(level, XAUDIO2_COMMIT_NOW) };
        }
    });
}

/// Buffers still queued on a voice.
fn queued(voice: &IXAudio2SourceVoice) -> u32 {
    let mut state = XAUDIO2_VOICE_STATE::default();
    // SAFETY: `state` is a live local; the flag asks only for the queue count.
    unsafe { voice.GetState(&mut state, XAUDIO2_VOICE_NOSAMPLESPLAYED) };
    state.BuffersQueued
}

/// Starts `pcm` on the first free voice.
fn play_on(audio: &Audio, pcm: &Pcm, volume: u32) -> Played {
    for voice in &audio.voices {
        if queued(voice) != 0 {
            continue;
        }
        let buffer = XAUDIO2_BUFFER {
            Flags: XAUDIO2_END_OF_STREAM,
            AudioBytes: (pcm.samples.len() * 4) as u32,
            pAudioData: pcm.samples.as_ptr().cast(),
            ..Default::default()
        };
        // SAFETY: the pack owning `pcm` outlives the voice: it is only dropped after audio closes.
        unsafe {
            let _ = voice.SetSourceSampleRate(pcm.rate);
            let _ = voice.SetVolume(volume as f32 / 100.0, XAUDIO2_COMMIT_NOW);
        }
        // SAFETY: the buffer points at `pcm`, which stays alive until the voice has played it.
        return if unsafe { voice.SubmitSourceBuffer(&buffer, None) }.is_ok() {
            Played::Yes
        } else {
            Played::Lost
        };
    }
    Played::Busy
}

/// Plays loaded sound `index`. Returns whether it started.
pub fn play_sound(index: usize) -> bool {
    let (outcome, window) = app::with(|a| {
        let audio = a.audio.borrow();
        let Some(audio) = audio.as_ref() else {
            return (Played::Busy, a.window.get());
        };
        let pack = a.pack.borrow();
        (
            play_on(audio, &pack.sounds[index], a.volume.get()),
            a.window.get(),
        )
    });
    match outcome {
        Played::Yes => true,
        Played::Busy => false,
        Played::Lost => {
            post(window, WM_AUDIO_LOST, 0, 0);
            false
        }
    }
}

/// True when no source voice still has a buffer queued. The self-test checks it after its sounds finish.
pub fn all_voices_idle() -> bool {
    app::with(|a| {
        let audio = a.audio.borrow();
        audio
            .as_ref()
            .is_some_and(|audio| audio.voices.iter().all(|v| queued(v) == 0))
    })
}
