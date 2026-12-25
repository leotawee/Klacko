//! Sound packs in %APPDATA%\thock\packs. Loading, listing and naming come from klacko-core; this file
//! adds the Windows rules: sounds the XAudio2 voices cannot play are left out, and the menus show at
//! most 50 packs.

use klacko_core::packs::{self as core_packs, ONLINE, Pack};
use klacko_core::wav::Pcm;
use windows::Win32::Media::Audio::XAudio2::{XAUDIO2_MAX_SAMPLE_RATE, XAUDIO2_MIN_SAMPLE_RATE};

use crate::app;
use crate::audio;
use crate::registry;

/// Menus have room for this many packs.
const MAX_LISTED: usize = 50;
/// Folders of 64 UTF-16 units or more are not listed.
const MAX_NAME_UNITS: usize = 64;

/// Packs that are listed, refreshed from disk. Returns how many there are.
pub fn list_packs() -> usize {
    let dir = app::with(|a| a.packs_dir.borrow().clone());
    let names = core_packs::listable(core_packs::list(&dir), MAX_LISTED, MAX_NAME_UNITS);
    let n = names.len();
    app::with(|a| *a.packnames.borrow_mut() = names);
    n
}

/// Menu title of a pack folder.
pub fn pack_title(folder: &str) -> String {
    core_packs::title(folder)
}

/// Folder name of an online pack, e.g. "click4-nk-creams".
pub fn pack_folder(index: usize) -> String {
    let (id, name) = ONLINE[index];
    core_packs::folder_name(id, name)
}

/// Drops the sounds XAudio2 cannot play (sample rates outside its range), keeping the order of the
/// rest, so generic and special indexes still point at the right sounds.
fn playable(pack: Pack) -> Pack {
    let fits = |pcm: &Pcm| (XAUDIO2_MIN_SAMPLE_RATE..=XAUDIO2_MAX_SAMPLE_RATE).contains(&pcm.rate);
    let mut map = vec![None; pack.sounds.len()];
    let mut out = Pack::default();
    for (i, pcm) in pack.sounds.into_iter().enumerate() {
        if fits(&pcm) {
            map[i] = Some(out.sounds.len());
            out.sounds.push(pcm);
        }
    }
    out.generic = pack.generic.iter().filter_map(|&i| map[i]).collect();
    for (slot, old) in out.special.iter_mut().zip(pack.special) {
        *slot = old.and_then(|i| map[i]);
    }
    out
}

/// Drops every loaded sound. Audio closes first: a voice may still be reading a buffer.
pub fn unload() {
    audio::audio_close();
    let old = app::with(|a| std::mem::take(&mut *a.pack.borrow_mut()));
    drop(old);
}

/// Loads the preferred pack (or the first usable one) and opens audio. False when no pack has a
/// generic sound, or audio cannot open; the loaded sounds stay in place when only audio fails.
pub fn reload() -> bool {
    let wanted = registry::reg_string("pack", 64);
    unload();
    list_packs();
    let dir = app::with(|a| a.packs_dir.borrow().clone());
    let listed = app::with(|a| a.packnames.borrow().clone());
    let Some(pack) = core_packs::choose_pack(&wanted, &listed, |name| {
        let pack = playable(core_packs::load(&dir.join(name)));
        pack.has_generic().then_some(pack)
    }) else {
        return false;
    };
    app::with(|a| *a.pack.borrow_mut() = pack);
    if !audio::audio_open() {
        audio::audio_close();
        return false;
    }
    true
}
