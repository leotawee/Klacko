//! Sound packs: the pinned online list, folder naming, and loading a pack from disk.

use std::fs;
use std::path::Path;

use crate::keys;
use crate::wav::{self, Pcm};

/// Pinned Monkeytype sound directory (a fixed commit, so the downloaded bytes are reproducible).
pub const SOUNDS_BASE: &str = "https://raw.githubusercontent.com/monkeytypegame/monkeytype/b03a2876651ae88743037329418e94128a29a317/frontend/static/sounds/";

/// Online packs as (id, name). Index into this slice is the online pack selector.
pub const ONLINE: &[(u32, &str)] = &[
    (1, "click"),
    (2, "beep"),
    (3, "pop"),
    (4, "nk creams"),
    (5, "typewriter"),
    (6, "osu"),
    (7, "hitmarker"),
    (14, "fist fight"),
    (15, "rubber keys"),
    (16, "fart"),
    (17, "akko lavenders"),
    (18, "cherrymx black abs"),
    (19, "cherrymx black pbt"),
    (20, "cherrymx blue abs"),
    (21, "cherrymx blue pbt"),
    (22, "cherrymx brown pbt"),
    (23, "kailih box white"),
    (24, "razer green"),
    (25, "tealios v2"),
    (26, "trust gxt"),
];

/// Folder name for an online pack: `click{id}-{name with spaces as dashes}`.
pub fn folder_name(id: u32, name: &str) -> String {
    format!("click{id}-{}", name.replace(' ', "-"))
}

/// Display title for this platform: the macOS rule on macOS, the Windows and Linux rule elsewhere.
pub fn title(folder: &str) -> String {
    title_for(folder, cfg!(target_os = "macos"))
}

/// Display title under one platform's rule. macOS strips a leading `click<digits>-` and turns
/// every `-` into a space, whatever the folder is called. Windows and Linux only rewrite a
/// folder that has the `click<digits>-` prefix, and only the dashes after it.
pub fn title_for(folder: &str, apple_rule: bool) -> String {
    if apple_rule {
        let rest = match folder.strip_prefix("click") {
            Some(rest) => {
                let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
                match rest[digits..].strip_prefix('-') {
                    Some(name) if digits > 0 => name,
                    _ => folder,
                }
            }
            None => folder,
        };
        return rest.replace('-', " ");
    }
    if let Some(rest) = folder.strip_prefix("click") {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0
            && let Some(name) = rest[digits..].strip_prefix('-')
        {
            return name.replace('-', " ");
        }
    }
    folder.to_string()
}

/// Name as used to match a special WAV stem or a `download <name>` argument.
pub fn norm_name(s: &str) -> String {
    s.to_lowercase().replace('-', " ")
}

/// Leftover staging folders from a download (`.part`, `.old`) are never packs.
pub fn is_scratch(name: &str) -> bool {
    (name.ends_with(".part") && name.len() > 5) || (name.ends_with(".old") && name.len() > 4)
}

/// Sorted names of the pack folders in `dir`: visible, not scratch, and holding a `.wav`.
pub fn list(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.') && !is_scratch(n))
        .filter(|n| has_wav(&dir.join(n)))
        .collect();
    names.sort();
    names
}

/// The stem of a `.wav` file name. The extension match is case-insensitive only on Windows,
/// where `*.wav` globbing is case-insensitive.
fn wav_stem(name: &str) -> Option<&str> {
    let n = name.len().checked_sub(".wav".len())?;
    let ext = name.get(n..)?;
    let is_wav = if cfg!(windows) {
        ext.eq_ignore_ascii_case(".wav")
    } else {
        ext == ".wav"
    };
    is_wav.then(|| &name[..n])
}

fn has_wav(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .filter_map(Result::ok)
            .any(|e| wav_stem(&e.file_name().to_string_lossy()).is_some())
    })
}

/// Loaded sounds. `sounds` owns the decoded audio; `generic` and `special` index into it.
/// The mixer addresses voices by index into `sounds`, so a pack must not be replaced while
/// any voice from it is still playing.
#[derive(Debug, Default)]
pub struct Pack {
    pub sounds: Vec<Pcm>,
    pub generic: Vec<usize>,
    pub special: [Option<usize>; 16],
}

/// At most this many sounds are decoded from one pack folder.
const MAX_LOADED: usize = 32;

impl Pack {
    pub fn has_generic(&self) -> bool {
        !self.generic.is_empty()
    }

    /// Sound for a key with special index `special`: its own file when present, silence for
    /// modifiers without one, otherwise a random generic sound. `below(n)` returns 0..n.
    pub fn pick(&self, special: u8, mut below: impl FnMut(usize) -> usize) -> Option<usize> {
        if let Some(i) = self.special[usize::from(special)] {
            return Some(i);
        }
        if keys::is_modifier(special) || self.generic.is_empty() {
            return None;
        }
        Some(self.generic[below(self.generic.len())])
    }
}

/// Decodes the WAVs in one pack folder. Files named after special keys go to `special`.
pub fn load(dir: &Path) -> Pack {
    let mut pack = Pack::default();
    let Ok(entries) = fs::read_dir(dir) else {
        return pack;
    };
    let mut files: Vec<_> = entries
        .filter_map(Result::ok)
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            !name.starts_with('.') && e.path().is_file()
        })
        .map(|e| e.file_name())
        .collect();
    files.sort();
    // Special-key files go first so the MAX_LOADED cap cannot drop them. `sort_by_key` is
    // stable, so each group keeps its name order.
    files.sort_by_key(|f| {
        let name = f.to_string_lossy();
        !wav_stem(&name).is_some_and(|stem| keys::index_of_name(stem) != 0)
    });

    for file in files {
        if pack.sounds.len() == MAX_LOADED {
            break;
        }
        let path = dir.join(&file);
        let name = file.to_string_lossy();
        let Some(stem) = wav_stem(&name) else {
            continue;
        };
        let Some(pcm) = fs::read(&path).ok().and_then(|b| wav::decode(&b)) else {
            eprintln!("klacko: skipping {}: not a supported WAV", path.display());
            continue;
        };
        // Special keys are matched by the exact stem; only the Windows lookup is case-insensitive.
        let idx = usize::from(keys::index_of_name(stem));
        let at = pack.sounds.len();
        pack.sounds.push(pcm);
        match idx {
            0 => pack.generic.push(at),
            _ => {
                pack.special[idx].get_or_insert(at);
            }
        }
    }
    pack
}

/// Loads `wanted` when it is present and has generic sounds, otherwise the first pack in
/// [`list`] order that does. Returns the loaded folder name with the pack.
pub fn load_preferred(packs_dir: &Path, wanted: &str) -> Option<(String, Pack)> {
    let names = list(packs_dir);
    if names.iter().any(|n| n == wanted) {
        let pack = load(&packs_dir.join(wanted));
        if pack.has_generic() {
            return Some((wanted.to_string(), pack));
        }
    }
    names.into_iter().find_map(|name| {
        let pack = load(&packs_dir.join(&name));
        pack.has_generic().then_some((name, pack))
    })
}

/// Tries `wanted` first, then each name in `listed` in order (skipping empty names and repeats
/// of `wanted`), and returns the first result `try_pack` produces.
pub fn choose_pack<T>(
    wanted: &str,
    listed: &[String],
    try_pack: impl FnMut(&str) -> Option<T>,
) -> Option<T> {
    std::iter::once(wanted)
        .chain(listed.iter().map(String::as_str).filter(|n| *n != wanted))
        .filter(|n| !n.is_empty())
        .find_map(try_pack)
}

/// Keeps the names shorter than `max_units` UTF-16 code units, then at most `limit` of them.
pub fn listable(names: Vec<String>, limit: usize, max_units: usize) -> Vec<String> {
    names
        .into_iter()
        .filter(|n| n.encode_utf16().count() < max_units)
        .take(limit)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_name_round_trips_through_the_windows_and_linux_title() {
        assert_eq!(folder_name(4, "nk creams"), "click4-nk-creams");
        assert_eq!(title_for("click4-nk-creams", false), "nk creams");
        assert_eq!(title_for("my-pack", false), "my-pack");
        assert_eq!(title_for("click-foo", false), "click-foo");
        assert_eq!(title_for("click12-a-b", false), "a b");
        assert_eq!(title_for("click", false), "click");
    }

    #[test]
    fn macos_title_strips_any_click_prefix_and_spaces_every_dash() {
        assert_eq!(title_for("click4-nk-creams", true), "nk creams");
        assert_eq!(title_for("my-pack", true), "my pack");
        assert_eq!(title_for("click-foo", true), "click foo");
        assert_eq!(title_for("click12-a-b", true), "a b");
        assert_eq!(title_for("click", true), "click");
    }

    fn tiny_wav() -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(b"RIFF");
        b.extend(40u32.to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes()); // PCM
        b.extend(1u16.to_le_bytes()); // mono
        b.extend(44100u32.to_le_bytes());
        b.extend(88200u32.to_le_bytes());
        b.extend(2u16.to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend(4u32.to_le_bytes());
        b.extend([0u8; 4]);
        b
    }

    #[test]
    fn special_stems_match_exactly_except_case_on_windows() {
        let dir = std::env::temp_dir().join(format!("klacko-load-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for f in ["1.wav", "Shift.wav", "space.wav"] {
            fs::write(dir.join(f), tiny_wav()).unwrap();
        }
        let pack = load(&dir);
        fs::remove_dir_all(&dir).unwrap();

        assert_eq!(pack.sounds.len(), 3);
        let space = usize::from(keys::index_of_name("space"));
        assert!(pack.special[space].is_some());
        // Specials decode before ordinary files, so generic sounds no longer start at index 0.
        #[cfg(windows)]
        {
            assert_eq!(
                pack.special[usize::from(keys::index_of_name("shift"))],
                Some(0)
            );
            assert_eq!(pack.generic.len(), 1, "1.wav is generic");
        }
        #[cfg(not(windows))]
        assert_eq!(
            pack.generic.len(),
            2,
            "1.wav and Shift.wav are generic off Windows"
        );
    }

    #[test]
    fn special_keys_survive_a_crowded_folder() {
        let dir = std::env::temp_dir().join(format!("klacko-load-crowd-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        // "space.wav" sorts after every numbered file, so the old first-fit loop dropped it
        // once 32 files had loaded; specials must be decoded first.
        for n in 1..=40 {
            fs::write(dir.join(format!("{n}.wav")), tiny_wav()).unwrap();
        }
        fs::write(dir.join("space.wav"), tiny_wav()).unwrap();
        let pack = load(&dir);
        fs::remove_dir_all(&dir).unwrap();

        assert_eq!(pack.sounds.len(), 32);
        assert!(pack.special[usize::from(keys::index_of_name("space"))].is_some());
        assert_eq!(
            pack.generic.len(),
            31,
            "rest of the cap goes to ordinary sounds"
        );
    }

    #[test]
    fn scratch_names_are_recognised() {
        assert!(is_scratch("click4-nk-creams.part"));
        assert!(is_scratch("click4-nk-creams.old"));
        assert!(!is_scratch(".part"));
        assert!(!is_scratch("pack"));
    }

    #[test]
    fn pick_prefers_special_then_generic() {
        let pcm = Pcm {
            samples: vec![0.0, 0.0],
            rate: 44100,
        };
        let mut pack = Pack {
            sounds: vec![pcm.clone(), pcm.clone(), pcm],
            generic: vec![0, 1],
            special: [None; 16],
        };
        pack.special[1] = Some(2);
        assert_eq!(pack.pick(1, |_| 0), Some(2));
        assert_eq!(pack.pick(0, |n| n - 1), Some(1));
        assert_eq!(
            pack.pick(10, |_| 0),
            None,
            "modifier without its own file is silent"
        );
        pack.generic.clear();
        assert_eq!(pack.pick(0, |_| 0), None);
    }

    #[test]
    fn choose_pack_tries_wanted_first_then_falls_through_to_listed() {
        let listed: Vec<String> = ["a", "wanted", "b"].map(String::from).into();
        let mut tried = Vec::new();
        let got = choose_pack("wanted", &listed, |n| {
            tried.push(n.to_string());
            (n == "b").then_some(n.to_string())
        });
        assert_eq!(got.as_deref(), Some("b"));
        assert_eq!(
            tried,
            ["wanted", "a", "b"],
            "wanted once, not repeated from the list"
        );
    }

    #[test]
    fn choose_pack_skips_an_empty_wanted_name() {
        let listed = vec!["a".to_string()];
        let mut tried = Vec::new();
        let got = choose_pack("", &listed, |n| {
            tried.push(n.to_string());
            Some(n.to_string())
        });
        assert_eq!(got.as_deref(), Some("a"));
        assert_eq!(tried, ["a"]);
    }

    #[test]
    fn listable_drops_names_of_64_units_or_more_and_caps_the_count() {
        let long63 = "a".repeat(63);
        let long64 = "a".repeat(64);
        let astral = "\u{1F3B5}".repeat(32); // 64 UTF-16 units
        let kept = listable(
            vec![long64, long63.clone(), astral, "x".to_string()],
            10,
            64,
        );
        assert_eq!(kept, vec![long63, "x".to_string()]);
        let capped = listable(vec!["a".into(), "b".into(), "c".into()], 2, 64);
        assert_eq!(capped, vec!["a".to_string(), "b".to_string()]);
    }
}
