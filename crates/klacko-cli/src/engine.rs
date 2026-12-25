// The engine: `klacko run` holds the lock, starts the keyboard helper and plays the sounds on
// the ALSA default device. Every other command only changes the settings file.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use alsa::pcm::{Access, Format, Frames, HwParams, PCM};
use alsa::{Direction, ValueOr};
use klacko_core::mixer::Mixer;
use klacko_core::packs::{self, Pack};

use crate::files::{HELPER, Settings, lock_path, mkdir_parents, packs_dir, settings_path};

pub const OUT_RATE: u32 = 44100;
// ~6 ms of output buffering, like the macOS engine.
const PERIOD: usize = 256;
// Seconds without a key press before the ALSA device is closed.
const IDLE_CLOSE: i64 = 5;

// The helper's pid, so a stopped engine takes its helper down with it.
static HELPER_PID: AtomicI32 = AtomicI32::new(0);

extern "C" fn engine_dies(_sig: libc::c_int) {
    let pid = HELPER_PID.load(Ordering::Relaxed);
    if pid > 0 {
        // SAFETY: kill is async-signal-safe.
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
    // SAFETY: _exit is async-signal-safe and skips the non-reentrant cleanup.
    unsafe { libc::_exit(0) };
}

fn flock(file: &File, op: libc::c_int) -> bool {
    // SAFETY: the descriptor is owned by `file` and flock takes no pointers.
    unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(file), op) == 0 }
}

// The lock file, opened without following a symlink.
fn open_lock(create: bool) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(lock_path())
}

// True when another engine holds the lock.
pub fn engine_running() -> bool {
    let Ok(file) = open_lock(false) else {
        return false;
    };
    let locked = flock(&file, libc::LOCK_EX | libc::LOCK_NB);
    if locked {
        flock(&file, libc::LOCK_UN);
    }
    !locked
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

// Loads the selected pack, or the first one with a generic sound. Sets `settings.pack` to the
// folder that was loaded.
pub fn load_pack(settings: &mut Settings) -> Option<Pack> {
    let (name, pack) = packs::load_preferred(&packs_dir(), &settings.pack)?;
    settings.pack = name;
    Some(pack)
}

// Small deterministic generator for the random generic sound. Output is not observable.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

fn settings_sig(file: &Path) -> Option<(i64, i64, u64)> {
    let m = fs::metadata(file).ok()?;
    Some((m.mtime(), m.mtime_nsec(), m.ino()))
}

// The ALSA default device: S16_LE, stereo, 44.1 kHz, 256-frame periods, 1024-frame buffer.
fn audio_open() -> Option<PCM> {
    let pcm = PCM::new("default", Direction::Playback, false).ok()?;
    {
        let hw = HwParams::any(&pcm).ok()?;
        hw.set_access(Access::RWInterleaved).ok()?;
        hw.set_format(Format::s16()).ok()?;
        hw.set_channels(2).ok()?;
        hw.set_rate_near(OUT_RATE, ValueOr::Nearest).ok()?;
        hw.set_period_size_near(PERIOD as Frames, ValueOr::Nearest)
            .ok()?;
        hw.set_buffer_size_near(PERIOD as Frames * 4).ok()?;
        pcm.hw_params(&hw).ok()?;
    }
    if let Ok(sw) = pcm.sw_params_current() {
        // A failed sw-params update keeps the device defaults.
        let _ = sw.set_avail_min(PERIOD as Frames);
        let _ = pcm.sw_params(&sw);
    }
    Some(pcm)
}

fn write_period(pcm: &PCM, data: &[i16]) -> alsa::Result<usize> {
    pcm.io_i16()?.writei(data)
}

fn is_epipe(res: &alsa::Result<usize>) -> bool {
    matches!(res, Err(e) if e.errno() == libc::EPIPE)
}

// Plays the sound for one key byte on a free voice. False when nothing was started.
fn play_byte(mixer: &Mixer, pack: &Pack, rng: &mut Rng, b: u8) -> bool {
    match pack.pick(b, |n| rng.below(n)) {
        Some(sound) => mixer.play(sound),
        None => false,
    }
}

// The keyboard helper. Dropping it on any exit after start kills and reaps it, so the
// helper never outlives the engine.
struct Helper(Child);

impl Drop for Helper {
    fn drop(&mut self) {
        // Clear the pid first: once the helper is reaped its number can belong to another process.
        HELPER_PID.store(0, Ordering::Relaxed);
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

// Starts the helper and returns it with its read end. None when it is missing or exits at
// once; the reason goes to stderr.
fn spawn_helper() -> Option<(Helper, ChildStdout)> {
    let helper_c = std::ffi::CString::new(HELPER).ok()?;
    // SAFETY: helper_c is a valid NUL-terminated path; access takes no other pointers.
    if unsafe { libc::access(helper_c.as_ptr(), libc::X_OK) } != 0 {
        eprintln!("klacko: {HELPER} is missing — run `sudo make -C linux install`");
        return None;
    }
    let spawned = Command::new(HELPER)
        .arg0("klacko-keys")
        .stdout(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(child) => Helper(child),
        Err(_) => {
            // A failed exec shows up as an exit after the same 300 ms wait.
            std::thread::sleep(Duration::from_millis(300));
            eprintln!("klacko: {HELPER} exited at once — cannot read any keyboard");
            return None;
        }
    };
    let stdout = child.0.stdout.take()?;
    // SAFETY: the fd is open and owned by `stdout`; F_SETFL with O_NONBLOCK takes no pointers.
    unsafe {
        libc::fcntl(
            std::os::fd::AsRawFd::as_raw_fd(&stdout),
            libc::F_SETFL,
            libc::O_NONBLOCK,
        )
    };
    HELPER_PID.store(child.0.id() as i32, Ordering::Relaxed);
    // A helper that cannot read any keyboard exits at once: surface that as a clear error.
    std::thread::sleep(Duration::from_millis(300));
    if let Ok(Some(_)) = child.0.try_wait() {
        eprintln!("klacko: {HELPER} exited at once — cannot read any keyboard");
        return None;
    }
    Some((child, stdout))
}

// One turn after another: reload settings, read keys, mix and write one period of audio.
fn engine_loop(helper: &mut ChildStdout, settings: &mut Settings, pack: &mut Pack, rng: &mut Rng) {
    let file: PathBuf = settings_path();
    let packs = packs_dir();
    let mut last_press = now_secs();
    // Settings change within about a second: volume applies at once, a pack change reloads the
    // sounds, and enabled=0 stops the engine (that is what `off` does).
    let mut sig = settings_sig(&file).unwrap_or((0, 0, 0));
    let mut mixer = Mixer::new();
    let mut pcm: Option<PCM> = None;
    let mut tail = 0u32; // silent periods still owed to the device after the last sound drains
    let mut audio_failed = false; // the "cannot open ALSA" line is logged once per outage
    let mut frames = [0i16; PERIOD * 2];

    loop {
        if let Some(now) = settings_sig(&file)
            && now != sig
        {
            sig = now;
            if !Settings::enabled() {
                break;
            }
            let was = settings.pack.clone();
            settings.load();
            if settings.pack != was {
                mixer = Mixer::new(); // park the voices before the pack goes
                match load_pack(settings) {
                    Some(loaded) => *pack = loaded,
                    None => {
                        eprintln!("klacko: no usable sound pack in {}", packs.display());
                        break;
                    }
                }
            }
        }

        // Keys from the helper. EOF or hangup means the helper is gone: report and stop.
        let timeout = if mixer.active() > 0 || tail > 0 {
            0
        } else {
            1000
        };
        let mut poll = libc::pollfd {
            fd: std::os::fd::AsRawFd::as_raw_fd(&*helper),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: poll is a valid pollfd array of length 1 for the duration of the call.
        unsafe { libc::poll(&mut poll, 1, timeout) };
        if poll.revents & libc::POLLIN != 0 {
            let mut bytes = [0u8; 64];
            match helper.read(&mut bytes) {
                Ok(0) => {
                    eprintln!("klacko: the keyboard helper went away");
                    break;
                }
                Ok(n) => {
                    for &b in &bytes[..n] {
                        if play_byte(&mixer, pack, rng, b) {
                            last_press = now_secs();
                        }
                    }
                }
                Err(_) => {}
            }
        }
        if poll.revents & (libc::POLLHUP | libc::POLLERR) != 0 {
            eprintln!("klacko: the keyboard helper went away");
            break;
        }

        // Audio: one period per loop turn; the write blocks about 6 ms, which paces the loop.
        if mixer.active() > 0 {
            let Some(dev) = pcm.take().or_else(audio_open) else {
                // A failed open drops the queued sounds: keeping them would spin on a dead device.
                mixer = Mixer::new();
                if !audio_failed {
                    audio_failed = true;
                    eprintln!("klacko: cannot open the ALSA default device — sounds are silent");
                }
                continue;
            };
            audio_failed = false;
            mixer.render_i16(pack, settings.volume as f32 / 100.0, OUT_RATE, &mut frames);
            let mut res = write_period(&dev, &frames);
            if is_epipe(&res) {
                // Underrun after an idle gap: recover and play this period too.
                let _ = dev.prepare();
                res = write_period(&dev, &frames);
            }
            // A lost device is dropped here and reopened on the next press. It has no tail to
            // play out: an owed tail without a device would keep the loop spinning.
            tail = 0;
            if !matches!(&res, Err(e) if e.errno() != libc::ESTRPIPE) {
                pcm = Some(dev);
                tail = 4; // the ALSA buffer still holds 4 periods of the sound's tail
            }
        } else if let Some(dev) = pcm.take() {
            if tail > 0 {
                // Play the buffered tail out before dropping anything.
                let silence = [0i16; PERIOD * 2];
                if is_epipe(&write_period(&dev, &silence)) {
                    let _ = dev.prepare();
                }
                tail -= 1;
                pcm = Some(dev);
            } else {
                let _ = dev.drop();
                let _ = dev.prepare();
                if now_secs() - last_press <= IDLE_CLOSE {
                    pcm = Some(dev);
                }
            }
        }
    }
}

// `klacko run`: the foreground engine. Returns the process exit code.
pub fn run() -> i32 {
    let lock_file = lock_path();
    mkdir_parents(&lock_file);
    let lock = open_lock(true)
        .ok()
        .filter(|f| flock(f, libc::LOCK_EX | libc::LOCK_NB));
    let Some(mut lock) = lock else {
        eprintln!("klacko: an engine is already running");
        return 1;
    };
    // A shorter pid must never leave stale digits behind.
    let _ = lock.set_len(0);
    let _ = lock.write_all(std::process::id().to_string().as_bytes());

    let mut settings = Settings::default();
    settings.load();
    if !Settings::enabled() {
        eprintln!("klacko: sound is off — run `klacko on`");
        return 1;
    }
    let Some(mut pack) = load_pack(&mut settings) else {
        eprintln!(
            "klacko: no usable sound pack in ~/.local/share/klacko/packs — try `klacko download`"
        );
        return 3;
    };
    // The guard keeps the helper owned until run returns, so every exit after start reaps it.
    let Some((_helper, mut helper)) = spawn_helper() else {
        return 1;
    };
    // SAFETY: engine_dies only calls async-signal-safe functions.
    unsafe {
        libc::signal(
            libc::SIGTERM,
            engine_dies as extern "C" fn(libc::c_int) as libc::sighandler_t,
        )
    };
    let seed = now_secs() as u64 ^ ((std::process::id() as u64) << 32) | 1;
    let mut rng = Rng(seed);
    engine_loop(&mut helper, &mut settings, &mut pack, &mut rng);
    0
}

// `klacko -t`: play every sound of the current pack once. Exit 0 when all of them finished.
pub fn selftest() -> i32 {
    let mut settings = Settings::default();
    settings.load();
    let Some(pack) = load_pack(&mut settings) else {
        eprintln!(
            "klacko: no usable sound pack in ~/.local/share/klacko/packs — try `klacko download`"
        );
        return 3;
    };
    let Some(pcm) = audio_open() else {
        eprintln!("klacko: cannot open the ALSA default device");
        return 1;
    };
    let mixer = Mixer::new();
    let mut frames = [0i16; PERIOD * 2];
    let mut played = 0;
    for i in 0..pack.sounds.len() {
        mixer.play(i);
        let mut started = true;
        while mixer.active() > 0 {
            mixer.render_i16(&pack, settings.volume as f32 / 100.0, OUT_RATE, &mut frames);
            let res = write_period(&pcm, &frames);
            if is_epipe(&res) {
                let _ = pcm.prepare();
            } else if res.is_err() {
                started = false;
                break;
            }
        }
        played += usize::from(started);
    }
    println!(
        "klacko: played {}/{} sounds from ~/.local/share/klacko/packs/{}",
        played,
        pack.sounds.len(),
        settings.pack
    );
    i32::from(played != pack.sounds.len())
}
