// The commands that drive the engine through the settings file, plus the pack, autostart and
// download commands. None of them touch audio.

use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use klacko_core::download::{self, Fetch};
use klacko_core::packs::{self, ONLINE};

use crate::engine::engine_running;
use crate::files::{
    Settings, home, is_dir, lock_path, mkdir_dir, mkdir_parents, packs_dir, set_setting, state_dir,
    write_file,
};
use crate::spawn::run_out;

// `start`: a detached engine, the way the desktop autostart runs it.
pub fn start() -> i32 {
    if engine_running() {
        println!("klacko: already running");
        return 0;
    }
    let Ok(exe) = std::env::current_exe() else {
        eprintln!("klacko: cannot locate the binary");
        return 1;
    };
    let dir = state_dir();
    mkdir_dir(&dir);
    let log = dir.join("klacko.log");
    let (out, err) = match OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(&log)
        .and_then(|f| Ok((f.try_clone()?, f)))
    {
        Ok((a, b)) => (Stdio::from(a), Stdio::from(b)),
        Err(_) => (Stdio::null(), Stdio::null()),
    };
    let mut cmd = Command::new(&exe);
    cmd.arg0("klacko")
        .arg("run")
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    // SAFETY: setsid is async-signal-safe and takes no pointers.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        })
    };
    let Ok(mut child) = cmd.spawn() else {
        eprintln!("klacko: failed to start — see {}", log.display());
        return 1;
    };
    // A failing engine (no pack, no helper, no keyboard) dies at once: say so now. The engine
    // itself waits about 300 ms for the helper, so give it well over that.
    for _ in 0..12 {
        std::thread::sleep(Duration::from_millis(100));
        if let Ok(Some(_)) = child.try_wait() {
            eprintln!("klacko: failed to start — see {}", log.display());
            return 1;
        }
    }
    println!("klacko: started");
    0
}

// `stop`: signal the engine named in the lock file and wait for it to release the lock.
pub fn stop() -> i32 {
    let file = lock_path();
    if !engine_running() {
        println!("klacko: not running");
        return 0;
    }
    let mut raw = Vec::new();
    if let Ok(f) = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&file)
    {
        let _ = f.take(31).read_to_end(&mut raw);
    }
    // Only a plain pid in [2, PID_MAX] is trusted: stale digits, a negative or an out-of-range
    // value would otherwise make kill() signal the wrong target (-1 means every process).
    let victim = std::str::from_utf8(&raw)
        .ok()
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|v| (2..=4194304).contains(v));
    let Some(victim) = victim else {
        eprintln!(
            "klacko: cannot stop: bad pid in {} — remove the file if it is stale",
            file.display()
        );
        return 1;
    };
    // SAFETY: kill takes no pointers; the pid is range-checked above.
    unsafe { libc::kill(victim as libc::pid_t, libc::SIGTERM) };
    for _ in 0..20 {
        if !engine_running() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("klacko: stopped");
    0
}

// `on` and `off`: the settings file is the switch the engine watches.
pub fn switch(on: bool) -> i32 {
    set_setting("enabled", if on { "1" } else { "0" });
    if on {
        println!("klacko: on");
        if !engine_running() {
            return start();
        }
    } else {
        println!("klacko: off (the engine stops within a second)");
    }
    0
}

// `volume [0-100]`: show or set the volume.
pub fn volume(arg: Option<&str>) -> i32 {
    match arg {
        Some(arg) => {
            // strtol accepts leading white space and a sign; anything else must be all digits.
            let parsed = arg
                .trim_start_matches([' ', '\t', '\n', '\x0b', '\x0c', '\r'])
                .parse::<i64>()
                .ok()
                .filter(|v| (0..=100).contains(v));
            let Some(v) = parsed else {
                eprintln!("klacko: volume must be 0-100");
                return 2;
            };
            set_setting("volume", &v.to_string());
            println!("klacko: volume {v}");
            0
        }
        None => {
            let mut s = Settings::default();
            s.load();
            println!("klacko: volume {}", s.volume as i32);
            0
        }
    }
}

// `status`: what the engine is doing. `-m` prints machine-readable lines for the GUI.
pub fn status(machine: bool) -> i32 {
    let mut s = Settings::default();
    s.load();
    let enabled = Settings::enabled();
    let packs = packs_dir();
    if machine {
        let autostart = home().join(".config/autostart/klacko.desktop");
        println!(
            "enabled={}\nrunning={}\nvolume={}\npack={}\npacks={}\nlogin={}",
            i32::from(enabled),
            i32::from(engine_running()),
            s.volume as i32,
            s.pack,
            usable_packs(&packs).len(),
            i32::from(autostart.exists()),
        );
        return 0;
    }
    println!(
        "klacko: {}, sound {}, volume {}, pack {} ({})",
        if engine_running() {
            "running"
        } else {
            "not running"
        },
        if enabled { "on" } else { "off" },
        s.volume as i32,
        if s.pack.is_empty() { "(none)" } else { &s.pack },
        if is_dir(&packs) {
            "packs folder present"
        } else {
            "packs folder missing"
        },
    );
    0
}

// A pack folder the engine can use: a visible directory holding a regular `.wav` file.
pub fn pack_usable(packs: &Path, name: &str) -> bool {
    let dir = packs.join(name);
    if !is_dir(&dir) {
        return false;
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        return false;
    };
    entries.flatten().any(|e| {
        let file = e.file_name().to_string_lossy().into_owned();
        file.len() >= 5
            && file.ends_with(".wav")
            && fs::metadata(e.path()).is_ok_and(|m| m.is_file())
    })
}

// Usable pack folder names in the packs folder, in directory order, at most 64.
fn usable_packs(packs: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(packs) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.') && !packs::is_scratch(n) && pack_usable(packs, n))
        .take(64)
        .collect()
}

// `packs`: list the installed packs; the selected one is starred.
// `-m` prints one line per pack as `<star>\t<folder>\t<title>` for the GUI.
pub fn list_packs(machine: bool) -> i32 {
    let packs = packs_dir();
    if fs::read_dir(&packs).is_err() {
        println!("klacko: no packs installed yet — try `klacko download`");
        return 3;
    }
    let mut s = Settings::default();
    s.load();
    let mut names = usable_packs(&packs);
    // Folders carry the download order in their click<N> prefix; sort to keep it stable.
    names.sort();
    if names.is_empty() {
        println!("klacko: no packs installed yet — try `klacko download`");
        return 3;
    }
    for name in &names {
        let title = packs::title(name);
        if machine {
            // A tab or newline in the name would corrupt the tab-separated line.
            if !name.contains(['\t', '\n']) {
                println!(
                    "{}\t{name}\t{title}",
                    if *name == s.pack { "*" } else { "" }
                );
            }
            continue;
        }
        println!(
            "{} {:<24} {}",
            if *name == s.pack { "*" } else { " " },
            name,
            if title != *name { title.as_str() } else { "" }
        );
    }
    0
}

// `pack <name>`: select a pack by folder name or title, with hyphen/space variants.
pub fn select_pack(want: &str) -> i32 {
    let packs = packs_dir();
    let want_norm = packs::norm_name(want);
    let mut chosen = want.to_string();
    if let Ok(entries) = fs::read_dir(&packs) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || packs::is_scratch(&name) {
                continue;
            }
            let title = packs::title(&name);
            if packs::norm_name(&name) == want_norm || packs::norm_name(&title) == want_norm {
                chosen = name;
                break;
            }
        }
    }
    if !pack_usable(&packs, &chosen) {
        eprintln!("klacko: no pack called {chosen} in {}", packs.display());
        return 1;
    }
    set_setting("pack", &chosen);
    println!("klacko: pack {chosen}");
    0
}

// `folder`: print the packs folder.
pub fn folder() -> i32 {
    println!("{}", packs_dir().display());
    0
}

// `login on|off`: start the engine at desktop login through an autostart entry.
pub fn login(on: bool) -> i32 {
    let file = home().join(".config/autostart/klacko.desktop");
    mkdir_parents(&file);
    if on {
        // ~/.local/bin is often not on the session PATH: write the absolute Exec.
        let Ok(exe) = std::env::current_exe() else {
            eprintln!("klacko: cannot locate the binary");
            return 1;
        };
        let desktop = format!(
            "[Desktop Entry]\nType=Application\nName=Klacko\nComment=Keyboard sounds\nExec={} start\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
            exe.display()
        );
        if !write_file(&file, desktop.as_bytes(), 0o644) {
            eprintln!("klacko: cannot write {}", file.display());
            return 1;
        }
    } else if let Err(e) = fs::remove_file(&file)
        && e.kind() != io::ErrorKind::NotFound
    {
        eprintln!("klacko: cannot remove {}", file.display());
        return 1;
    }
    println!("klacko: autostart {}", if on { "on" } else { "off" });
    0
}

// Downloads one online pack, or lists them when `want` is None or "--list".
pub fn download(want: Option<&str>) -> i32 {
    let packs = packs_dir();
    mkdir_dir(&packs);

    if want == Some("--list") {
        // Machine-readable for the GUI: folder<TAB>title.
        for &(id, name) in ONLINE {
            let folder = packs::folder_name(id, name);
            println!("{folder}\t{}", packs::title(&folder));
        }
        return 0;
    }
    let Some(want) = want else {
        println!("klacko: Monkeytype sound packs — `klacko download <name>` installs one:");
        for &(id, name) in ONLINE {
            let folder = packs::folder_name(id, name);
            println!("  {folder:<24} ({name})");
        }
        return 0;
    };

    let want_norm = packs::norm_name(want);
    let found = ONLINE.iter().position(|&(id, name)| {
        let folder = packs::folder_name(id, name);
        packs::norm_name(&folder) == want_norm || packs::norm_name(name) == want_norm
    });
    let Some(index) = found else {
        eprintln!("klacko: no online pack called {want} — run `klacko download` for the list");
        return 1;
    };
    let (id, name) = ONLINE[index];
    let folder = packs::folder_name(id, name);

    // A sound counts only when it is a RIFF file of at least 44 bytes, as the engine checks.
    let mut got = 0u32;
    let mut fetch = |url: &str| -> Fetch {
        // No `curl -f`: its exit 22 lumps 429 and 503 in with the expected 404.
        let (rc, out) = run_out(&["curl", "-sS", "--max-time", "30", "-w", "%{http_code}", url]);
        match classify_http(rc, &out) {
            Fetch::Data(data) => {
                got += 1;
                Fetch::Data(data)
            }
            other => other,
        }
    };
    match download::download_pack(&packs, index, &mut fetch) {
        Ok(count) => {
            set_setting("pack", &folder);
            println!(
                "klacko: downloaded {count} sounds from \"{name}\" ({folder}) — pack selected"
            );
            0
        }
        Err(_) => {
            eprintln!("klacko: download of {folder} failed (got {got} sounds) — nothing was kept");
            1
        }
    }
}

// Splits curl's trailing "%{http_code}" off the response body. A body that is too short to
// carry the code (a connection error, no HTTP reply) reads as status 0.
fn split_status(out: &[u8]) -> (u16, &[u8]) {
    let cut = out.len().saturating_sub(3);
    let code = std::str::from_utf8(&out[cut..])
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    (code, &out[..cut])
}

// A 200 body is sound data, a 404 is the expected end of the pack, and anything else (a 429
// or 503 for example) is a failed request. So is any curl error: a transfer cut off half way
// still reports 200.
fn classify_http(rc: i32, out: &[u8]) -> Fetch {
    if rc != 0 {
        return Fetch::Failed;
    }
    let (code, body) = split_status(out);
    match code {
        404 => Fetch::NotFound,
        200 if body.len() >= 44
            && body.starts_with(b"RIFF")
            && body.len() <= download::MAX_FILE =>
        {
            Fetch::Data(body.to_vec())
        }
        _ => Fetch::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_status_reads_the_trailing_code() {
        assert_eq!(split_status(b"RIFF-data200"), (200, &b"RIFF-data"[..]));
        assert_eq!(split_status(b""), (0, &b""[..]));
        assert_eq!(split_status(b"ab"), (0, &b""[..])); // too short for a code
    }

    #[test]
    fn classify_http_tells_404_from_other_errors() {
        let mut sound = b"RIFF".to_vec();
        sound.resize(60, 0);
        sound.extend_from_slice(b"200");
        assert!(matches!(classify_http(0, &sound), Fetch::Data(_)));
        // curl 18: the connection closed before the whole file arrived.
        assert!(matches!(classify_http(18, &sound), Fetch::Failed));

        assert!(matches!(classify_http(0, b"404"), Fetch::NotFound));
        // These two were indistinguishable under `curl -f` (both exit 22).
        assert!(matches!(classify_http(0, b"RIFF503"), Fetch::Failed));
        assert!(matches!(classify_http(7, b"000"), Fetch::Failed)); // no HTTP reply
        assert!(matches!(classify_http(0, b"RIFF200"), Fetch::Failed)); // too short to be a sound
    }
}
