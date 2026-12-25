// `update [--check] [--yes]`: fetch the newest release, verify its signature, and replace this
// binary (and the GUI and helper when they are installed) atomically.

use std::ffi::{CStr, CString, OsString};
use std::io::{self, BufRead, IsTerminal, Write};
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use klacko_core::update;

use crate::files::{HELPER, REPO, VERSION, mkdir_dir, rmtree, slurp, state_dir, write_file};
use crate::spawn::{run_fg, run_out};

// The machine name and its release architecture ("" when there is no release for it).
fn machine_arch() -> Option<(String, &'static str)> {
    // SAFETY: utsname is plain data that uname fills; it takes no other pointers.
    let machine = unsafe {
        let mut sys: libc::utsname = std::mem::zeroed();
        if libc::uname(&mut sys) != 0 {
            return None;
        }
        CStr::from_ptr(sys.machine.as_ptr())
            .to_string_lossy()
            .into_owned()
    };
    let arch = match machine.as_str() {
        "x86_64" | "amd64" => "x86_64",
        "aarch64" | "arm64" => "aarch64",
        _ => "",
    };
    Some((machine, arch))
}

// Creates a fresh scratch folder under `dir` with mkdtemp.
fn make_scratch(dir: &Path) -> Option<PathBuf> {
    let template = CString::new(dir.join("update-XXXXXX").into_os_string().into_vec()).ok()?;
    let mut bytes = template.into_bytes_with_nul();
    // SAFETY: bytes is a writable NUL-terminated template that mkdtemp rewrites in place.
    let ptr = unsafe { libc::mkdtemp(bytes.as_mut_ptr().cast()) };
    if ptr.is_null() {
        return None;
    }
    bytes.pop();
    Some(PathBuf::from(OsString::from_vec(bytes)))
}

// Replaces `target` with `data` through a staging file and a rename.
fn replace_file(target: &Path, data: &[u8], staging: &Path) -> bool {
    write_file(staging, data, 0o755) && std::fs::rename(staging, target).is_ok()
}

// The first line of `bytes`, at most 63 bytes, as the version the archive reports.
fn reported_version(bytes: &[u8]) -> String {
    let head = &bytes[..bytes.len().min(63)];
    let text = String::from_utf8_lossy(head);
    text.split(['\r', '\n']).next().unwrap_or("").to_string()
}

pub fn update(args: &[String]) -> i32 {
    let mut check_only = false;
    let mut yes = false;
    for arg in args {
        match arg.as_str() {
            "--check" => check_only = true,
            "--yes" => yes = true,
            _ => return crate::usage(),
        }
    }

    // releases/latest redirects to .../releases/tag/v<version>: follow it and read the URL.
    let latest = format!("{REPO}/releases/latest");
    let (rc, out) = run_out(&[
        "curl",
        "-fsSL",
        "--max-time",
        "30",
        "-o",
        "/dev/null",
        "-w",
        "%{url_effective}",
        &latest,
    ]);
    let target = String::from_utf8_lossy(&out).into_owned();
    let tag_at = target.find("/releases/tag/");
    let Some(tag_at) = tag_at.filter(|_| rc == 0) else {
        eprintln!("klacko: cannot reach {REPO}/releases/latest");
        return 1;
    };
    let tag = target[tag_at + "/releases/tag/".len()..]
        .split('/')
        .next()
        .unwrap_or("");
    let candidate = tag.strip_prefix('v').unwrap_or(tag);
    if !update::newer(candidate, VERSION) {
        println!("klacko: {VERSION} is up to date (latest release: {candidate})");
        return 0;
    }
    if check_only {
        // The GUI asks "is there something newer" without applying it.
        println!("newest={candidate}");
        return 0;
    }
    if !yes {
        print!("klacko: update to {candidate}? [y/N] ");
        let _ = io::stdout().flush();
        let mut answer = String::new();
        let read = io::stdin().lock().read_line(&mut answer).unwrap_or(0);
        if read == 0 || !matches!(answer.as_bytes().first(), Some(b'y' | b'Y')) {
            println!("klacko: update cancelled");
            return 0;
        }
    }

    let Some((machine, arch)) = machine_arch() else {
        eprintln!("klacko: cannot read the machine name");
        return 1;
    };
    if arch.is_empty() {
        eprintln!("klacko: no release for {machine}");
        return 1;
    }
    let dir = state_dir();
    mkdir_dir(&dir);
    let tar = dir.join("update.tar.gz");
    let sig = dir.join("update.tar.gz.sig");
    let url =
        format!("{REPO}/releases/download/v{candidate}/Klacko-{candidate}-linux-{arch}.tar.gz");
    let url_sig = format!("{url}.sig");
    let tar_s = tar.to_string_lossy().into_owned();
    let sig_s = sig.to_string_lossy().into_owned();
    let (rc1, _) = run_out(&["curl", "-fsSL", "--max-time", "300", "-o", &tar_s, &url]);
    let rc2 = if rc1 == 0 {
        run_out(&["curl", "-fsSL", "--max-time", "60", "-o", &sig_s, &url_sig]).0
    } else {
        rc1
    };
    if rc1 != 0 || rc2 != 0 {
        eprintln!("klacko: download of {candidate} failed");
        return 1;
    }

    let signed = match (slurp(&tar), slurp(&sig)) {
        (Some(data), Some(signature)) => update::signed(&data, &signature),
        _ => false,
    };
    if !signed {
        eprintln!("klacko: the update failed its signature check — nothing was changed");
        let _ = std::fs::remove_file(&tar);
        let _ = std::fs::remove_file(&sig);
        return 1;
    }

    let Some(scratch) = make_scratch(&dir) else {
        eprintln!("klacko: cannot create a scratch folder");
        return 1;
    };
    let scratch_s = scratch.to_string_lossy().into_owned();
    if run_out(&["tar", "-xzf", &tar_s, "-C", &scratch_s]).0 != 0 {
        eprintln!("klacko: the downloaded archive is broken");
        rmtree(&scratch);
        return 1;
    }

    // Replay protection, like the macOS app: the archive may be legitimately signed but old
    // (a stolen tag). Only proceed when the extracted binary is really newer.
    let newbin = scratch.join("klacko");
    let newbin_s = newbin.to_string_lossy().into_owned();
    let (rc, reported) = run_out(&[newbin_s.as_str(), "version"]);
    if rc != 0 {
        eprintln!("klacko: the archive's klacko binary does not run");
        rmtree(&scratch);
        return 1;
    }
    let reported = reported_version(&reported);
    if !update::newer(&reported, VERSION) {
        let shown = if reported.is_empty() {
            "(unknown)"
        } else {
            reported.as_str()
        };
        eprintln!(
            "klacko: the signed archive contains {shown}, not newer than this {VERSION} — nothing was changed"
        );
        rmtree(&scratch);
        return 1;
    }

    let Ok(me) = std::env::current_exe() else {
        eprintln!("klacko: cannot locate the running binary");
        rmtree(&scratch);
        return 1;
    };
    let Some(nbin) = slurp(&newbin) else {
        eprintln!("klacko: the archive has no klacko binary");
        rmtree(&scratch);
        return 1;
    };
    // Replace next to the running binary and rename over it: an atomic cutover.
    let me_dir = me.parent().unwrap_or(Path::new("/")).to_path_buf();
    let staging = me_dir.join(format!(".klacko.new.{}", std::process::id()));
    if !replace_file(&me, &nbin, &staging) {
        eprintln!("klacko: cannot replace {}", me.display());
        rmtree(&scratch);
        return 1;
    }

    // A GUI install updates itself too, when the tarball carries it (CLI installs stay CLI).
    let newgui = scratch.join("klacko-gui");
    let mygui = me_dir.join("klacko-gui");
    if let (Some(gdata), Some(_)) = (slurp(&newgui), slurp(&mygui)) {
        let staging2 = me_dir.join(format!(".klacko-gui.new.{}", std::process::id()));
        if replace_file(&mygui, &gdata, &staging2) {
            println!("klacko: the GUI was updated too");
        }
    }

    // The helper needs root to install. A terminal gets sudo; without one (the GUI, an
    // autostart) pkexec asks for the password and reports cancel or failure.
    let newkeys = slurp(&scratch.join("klacko-keys"));
    let mut helper_pending = false;
    match &newkeys {
        Some(nkeys) if slurp(Path::new(HELPER)).as_deref() != Some(nkeys.as_slice()) => {
            let tty = io::stdin().is_terminal();
            println!(
                "klacko: the keyboard helper changed — installing it needs your {}:",
                if tty { "password" } else { "approval" }
            );
            let tool = if tty { "sudo" } else { "pkexec" };
            let newkeys_s = scratch.join("klacko-keys").to_string_lossy().into_owned();
            let rc = run_fg(&[
                tool, "install", "-o", "root", "-g", "input", "-m", "2755", &newkeys_s, HELPER,
            ]);
            if rc == 127 {
                eprintln!("klacko: neither sudo nor pkexec is available");
            } else if rc != 0 {
                eprintln!("klacko: the helper install was cancelled or failed ({rc})");
            }
            helper_pending = rc != 0;
        }
        Some(_) => {}
        None => eprintln!(
            "klacko: note — the archive has no klacko-keys, the helper was left unchanged"
        ),
    }

    // The scratch folder is removed below, so a failed install keeps a copy of the new helper
    // in the state folder and prints the command that installs it.
    let keep = state_dir().join("klacko-keys");
    if helper_pending {
        let kept = newkeys
            .as_deref()
            .is_some_and(|nkeys| write_file(&keep, nkeys, 0o755));
        if kept {
            println!(
                "klacko: install the new helper by hand with:\n  sudo install -o root -g input -m 2755 {} {HELPER}",
                shell_quote(&keep.to_string_lossy())
            );
        } else {
            eprintln!(
                "klacko: cannot keep the new helper at {} — the keyboard helper stays the old one",
                keep.display()
            );
        }
    }

    rmtree(&scratch);
    let _ = std::fs::remove_file(&tar);
    let _ = std::fs::remove_file(&sig);
    if helper_pending {
        println!(
            "klacko: updated to {candidate}, but the keyboard helper is still the old one — restart with `klacko stop && klacko start` if it is running"
        );
    } else {
        // A copy from an earlier failed install is stale now that the helper matches.
        let _ = std::fs::remove_file(&keep);
        println!(
            "klacko: updated to {candidate} — restart with `klacko stop && klacko start` if it is running"
        );
    }
    0
}

// Single-quotes `s` for a POSIX shell, so a path with spaces pastes as one word.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_quote_keeps_a_path_as_one_word() {
        assert_eq!(
            shell_quote("/home/a b/klacko-keys"),
            "'/home/a b/klacko-keys'"
        );
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
    }
}
