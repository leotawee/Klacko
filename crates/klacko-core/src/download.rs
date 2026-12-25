//! Downloads one online pack into the packs folder. The pack is staged in `<folder>.part`,
//! unrelated files from the old pack are carried over, and it is swapped in only after every
//! sound arrived, so a failed download leaves the old pack intact.

use std::fs;
use std::path::Path;

use crate::packs::{ONLINE, SOUNDS_BASE, folder_name};

/// Result of fetching one sound file.
pub enum Fetch {
    Data(Vec<u8>),
    /// The sound does not exist: this is the end of the pack.
    NotFound,
    Failed,
}

pub const MAX_SOUNDS: u32 = 32;
pub const MAX_FILE: usize = 4 << 20;

/// Downloads online pack `online_index` into `packs_dir`. Returns the number of sounds
/// stored. `fetch` is called with each sound's URL in order, starting at `1.wav`.
pub fn download_pack(
    packs_dir: &Path,
    online_index: usize,
    fetch: &mut dyn FnMut(&str) -> Fetch,
) -> Result<usize, String> {
    let &(id, name) = ONLINE.get(online_index).ok_or("unknown online pack")?;
    let folder = folder_name(id, name);
    let dst = packs_dir.join(&folder);
    let old = packs_dir.join(format!("{folder}.old"));
    let part = packs_dir.join(format!("{folder}.part"));

    // A crash between the two renames in `swap_in` leaves only `.old`.
    if !dst.exists() && old.exists() {
        fs::rename(&old, &dst).map_err(|e| e.to_string())?;
    }

    let _ = fs::remove_dir_all(&part);
    fs::create_dir_all(&part).map_err(|e| e.to_string())?;
    let result = fill(&part, id, name, fetch)
        .and_then(|count| carry_over(&dst, &part).map(|()| count))
        .and_then(|count| swap_in(packs_dir, &folder, &part).map(|()| count));
    if result.is_err() {
        let _ = fs::remove_dir_all(&part);
    }
    result
}

fn fill(
    part: &Path,
    id: u32,
    name: &str,
    fetch: &mut dyn FnMut(&str) -> Fetch,
) -> Result<usize, String> {
    let mut count = 0;
    let mut ended = false;
    for n in 1..=MAX_SOUNDS {
        match fetch(&format!("{SOUNDS_BASE}click{id}/{n}.wav")) {
            Fetch::NotFound => {
                ended = true;
                break;
            }
            Fetch::Failed => return Err(format!("download of sound {n} failed")),
            Fetch::Data(b) => {
                if b.len() < 44 || b.len() > MAX_FILE || !b.starts_with(b"RIFF") {
                    return Err(format!("sound {n} is not a WAV file"));
                }
                fs::write(part.join(format!("{n}.wav")), &b).map_err(|e| e.to_string())?;
                count += 1;
            }
        }
    }
    if !ended || count == 0 {
        return Err("pack has no sounds or is larger than the limit".into());
    }
    let source = format!(
        "Source: {SOUNDS_BASE}click{id}/ - Monkeytype \"{name}\"\nLicence: GPL-3.0 - https://github.com/monkeytypegame/monkeytype\n"
    );
    fs::write(part.join("SOURCE.txt"), source).map_err(|e| e.to_string())?;
    Ok(count)
}

/// Copies the files of the existing pack into the new download, so user-added sounds survive a
/// re-download. Skipped: any name the new download already has (`SOURCE.txt`, the fetched
/// sounds), and the downloader's own numbered names `<n>.wav` for `1..=MAX_SOUNDS`, so a
/// numbered sound the source dropped is not carried over. `space.wav`, `01.wav`, `33.wav` and
/// `notes.txt` are kept. Any copy error fails the whole download.
fn carry_over(dst: &Path, part: &Path) -> Result<(), String> {
    let Ok(entries) = fs::read_dir(dst) else {
        return Ok(());
    };
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name();
        let downloader_name =
            (1..=MAX_SOUNDS).any(|n| name.to_str() == Some(format!("{n}.wav").as_str()));
        let target = part.join(&name);
        if downloader_name || target.exists() {
            continue;
        }
        fs::copy(&path, &target).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Moves `part` to `packs_dir/folder`, keeping the previous pack if any step fails.
fn swap_in(packs_dir: &Path, folder: &str, part: &Path) -> Result<(), String> {
    let dst = packs_dir.join(folder);
    let old = packs_dir.join(format!("{folder}.old"));
    let _ = fs::remove_dir_all(&old);
    let had_old = dst.exists();
    if had_old {
        fs::rename(&dst, &old).map_err(|e| e.to_string())?;
    }
    if let Err(e) = fs::rename(part, &dst) {
        if had_old {
            let _ = fs::rename(&old, &dst);
        }
        return Err(e.to_string());
    }
    if had_old {
        let _ = fs::remove_dir_all(&old);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn wav() -> Vec<u8> {
        let mut v = b"RIFF\0\0\0\0WAVE".to_vec();
        v.resize(64, 0);
        v
    }

    fn fake(sounds: usize) -> impl FnMut(&str) -> Fetch {
        let served = Cell::new(0);
        move |url: &str| {
            assert!(url.ends_with(".wav"));
            if served.get() == sounds {
                return Fetch::NotFound;
            }
            served.set(served.get() + 1);
            Fetch::Data(wav())
        }
    }

    fn dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("klacko-core-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn success_writes_pack_and_source() {
        let d = dir("ok");
        let n = download_pack(&d, 3, &mut fake(3)).unwrap();
        assert_eq!(n, 3);
        let pack = d.join(folder_name(4, "nk creams"));
        assert!(pack.join("3.wav").is_file());
        assert!(pack.join("SOURCE.txt").is_file());
        assert!(
            !d.join(format!("{}.part", folder_name(4, "nk creams")))
                .exists()
        );
    }

    #[test]
    fn missing_first_file_is_an_error() {
        let d = dir("empty");
        assert!(download_pack(&d, 3, &mut fake(0)).is_err());
        assert!(!d.join(folder_name(4, "nk creams")).exists());
    }

    #[test]
    fn failure_midway_keeps_old_pack() {
        let d = dir("keep");
        download_pack(&d, 3, &mut fake(2)).unwrap();
        let folder = d.join(folder_name(4, "nk creams"));
        fs::write(folder.join("marker"), "old").unwrap();

        let calls = Cell::new(0);
        let mut failing = |_: &str| {
            calls.set(calls.get() + 1);
            if calls.get() == 2 {
                Fetch::Failed
            } else {
                Fetch::Data(wav())
            }
        };
        assert!(download_pack(&d, 3, &mut failing).is_err());
        assert_eq!(fs::read_to_string(folder.join("marker")).unwrap(), "old");
        assert!(
            !d.join(format!("{}.part", folder_name(4, "nk creams")))
                .exists()
        );
    }

    #[test]
    fn non_riff_body_is_an_error() {
        let d = dir("bad");
        let mut bad = |_: &str| Fetch::Data(vec![b'x'; 100]);
        assert!(download_pack(&d, 3, &mut bad).is_err());
    }

    #[test]
    fn redownload_keeps_user_file_and_updates_numbered_file() {
        let d = dir("keep-user");
        download_pack(&d, 3, &mut fake(2)).unwrap();
        let folder = d.join(folder_name(4, "nk creams"));
        fs::write(folder.join("space.wav"), b"mine").unwrap();

        let mut fresh = b"RIFF\0\0\0\0WAVEnew".to_vec();
        fresh.resize(64, 0);
        let served = Cell::new(0);
        let mut two = |_: &str| {
            if served.get() == 2 {
                return Fetch::NotFound;
            }
            served.set(served.get() + 1);
            Fetch::Data(fresh.clone())
        };
        download_pack(&d, 3, &mut two).unwrap();
        assert_eq!(fs::read(folder.join("space.wav")).unwrap(), b"mine");
        assert_eq!(fs::read(folder.join("1.wav")).unwrap(), fresh);
        assert!(
            !d.join(format!("{}.old", folder_name(4, "nk creams")))
                .exists()
        );
    }

    #[test]
    fn redownload_drops_dropped_numbered_sounds_but_keeps_user_files() {
        let d = dir("carry");
        download_pack(&d, 3, &mut fake(2)).unwrap();
        let folder = d.join(folder_name(4, "nk creams"));
        fs::write(folder.join("5.wav"), b"dropped by the source").unwrap();
        fs::write(folder.join("space.wav"), b"mine").unwrap();
        fs::write(folder.join("01.wav"), b"also mine").unwrap();
        fs::write(folder.join("SOURCE.txt"), b"stale").unwrap();

        download_pack(&d, 3, &mut fake(1)).unwrap();
        assert!(
            !folder.join("5.wav").exists(),
            "a numbered sound the source dropped is not kept"
        );
        assert_eq!(fs::read(folder.join("space.wav")).unwrap(), b"mine");
        assert_eq!(fs::read(folder.join("01.wav")).unwrap(), b"also mine");
        assert!(
            fs::read_to_string(folder.join("SOURCE.txt"))
                .unwrap()
                .contains("Source: "),
            "the fresh SOURCE.txt is not overwritten by the old one"
        );
    }

    #[test]
    fn leftover_old_pack_is_restored_before_download() {
        let d = dir("recover");
        download_pack(&d, 3, &mut fake(2)).unwrap();
        let folder = d.join(folder_name(4, "nk creams"));
        let old = d.join(format!("{}.old", folder_name(4, "nk creams")));
        fs::rename(&folder, &old).unwrap();
        assert!(!folder.exists());
        // The download fails, but the recovered pack must still be in place.
        assert!(download_pack(&d, 3, &mut |_: &str| Fetch::Failed).is_err());
        assert!(folder.join("1.wav").is_file());
        assert!(!old.exists());
    }
}
