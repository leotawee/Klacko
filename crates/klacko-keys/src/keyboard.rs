// The Linux side of klacko-keys: find the keyboards, read presses, write one byte per press.
// The byte protocol and the trust boundary are described in main.rs.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt as _};
use std::process::ExitCode;

const MAX_DEVICES: usize = 64;

// Linux input ABI (linux/input-event-codes.h): the codes the helper reacts to.
const EV_KEY: u16 = 0x01;
const KEY_A: usize = 30;
const BTN_MISC: u16 = 0x100;

// struct input_event (linux/input.h): the layout the kernel writes to a device fd.
#[repr(C)]
#[derive(Clone, Copy)]
struct InputEvent {
    time: libc::timeval,
    kind: u16,
    code: u16,
    value: i32,
}

const EVENT_SIZE: usize = std::mem::size_of::<InputEvent>();
const READ_EVENTS: usize = 32;
const READ_BYTES: usize = EVENT_SIZE * READ_EVENTS;

// Linux `EVIOCGBIT(ev, len)`: _IOC(_IOC_READ, 'E', 0x20 + ev, len). The generic _IOC layout
// (direction in bits 30-31, size in 16-29, type in 8-15, number in 0-7) is shared by x86_64
// and aarch64, the only targets this helper ships for.
const fn eviocgbit(ev: u32, len: u32) -> libc::c_ulong {
    const IOC_READ: u32 = 2;
    const TYPE_E: u32 = b'E' as u32;
    ((IOC_READ << 30) | (len << 16) | (TYPE_E << 8) | (0x20 + ev)) as libc::c_ulong
}

// Key code -> sound index. Unlisted codes are ordinary keys: index 0.
fn key_index(code: u16) -> u8 {
    match code {
        57 => 1,         // KEY_SPACE
        28 => 2,         // KEY_ENTER
        15 => 3,         // KEY_TAB
        14 => 4,         // KEY_BACKSPACE
        1 => 5,          // KEY_ESC
        105 => 6,        // KEY_LEFT
        106 => 7,        // KEY_RIGHT
        103 => 8,        // KEY_UP
        108 => 9,        // KEY_DOWN
        42 | 54 => 10,   // KEY_LEFTSHIFT, KEY_RIGHTSHIFT
        29 | 97 => 11,   // KEY_LEFTCTRL, KEY_RIGHTCTRL
        56 | 100 => 12,  // KEY_LEFTALT, KEY_RIGHTALT
        125 | 126 => 13, // KEY_LEFTMETA, KEY_RIGHTMETA
        58 => 14,        // KEY_CAPSLOCK
        _ => 0,
    }
}

struct Device {
    // Dropping the File closes the device.
    file: File,
    // The file name identifies the device: fd numbers are recycled.
    name: Vec<u8>,
}

impl Device {
    fn fd(&self) -> RawFd {
        self.file.as_raw_fd()
    }
}

// A keyboard announces itself by having KEY_A (an alphabetic keyboard, not a mouse or power
// button). EVIOCGBIT is the only ioctl used, and only to look, never to grab.
fn is_keyboard(fd: RawFd) -> bool {
    let mut bits = [0u8; KEY_A.div_ceil(8)];
    let len = bits.len() as u32;
    // SAFETY: fd is an open descriptor and bits is writable for exactly `len` bytes, the size EVIOCGBIT is asked for.
    let rc = unsafe { libc::ioctl(fd, eviocgbit(EV_KEY as u32, len) as _, bits.as_mut_ptr()) };
    rc >= 0 && bits[KEY_A / 8] & (1 << (KEY_A % 8)) != 0
}

// Opens every event* in /dev/input that is a keyboard and not open yet.
fn scan(devices: &mut Vec<Device>) {
    let Ok(dir) = std::fs::read_dir("/dev/input") else {
        return;
    };
    for entry in dir {
        if devices.len() >= MAX_DEVICES {
            break;
        }
        // A failed readdir ends the scan.
        let Ok(entry) = entry else {
            break;
        };
        let name = entry.file_name().into_vec();
        if !name.starts_with(b"event") || devices.iter().any(|d| d.name == name) {
            continue;
        }
        // A device we cannot read is skipped silently.
        let path = std::path::Path::new("/dev/input").join(std::ffi::OsStr::from_bytes(&name));
        let Ok(file) = OpenOptions::new().read(true).open(path) else {
            continue;
        };
        if is_keyboard(file.as_raw_fd()) {
            devices.push(Device { file, name });
        }
    }
}

// One byte per press. A failed write (reader gone: SIGPIPE is ignored by the Rust runtime, so
// the write fails with EPIPE) ends the helper at once.
fn emit(byte: u8) {
    let out = [byte];
    // SAFETY: out is a valid, initialised 1-byte buffer for the duration of the call.
    let rc = unsafe { libc::write(libc::STDOUT_FILENO, out.as_ptr().cast(), 1) };
    if rc != 1 {
        // SAFETY: _exit has no preconditions and never returns; no destructors are wanted.
        unsafe { libc::_exit(0) };
    }
}

pub fn run() -> ExitCode {
    // SAFETY: inotify_init takes no pointers.
    let notify = unsafe { libc::inotify_init() };
    // IN_ATTRIB too: udev sets the group only after the node appears, so the first open of a
    // fresh device fails and must be retried when the permissions land.
    let watch = if notify < 0 {
        -1
    } else {
        // SAFETY: notify is a valid inotify fd and the path is a NUL-terminated literal.
        unsafe {
            libc::inotify_add_watch(
                notify,
                c"/dev/input".as_ptr(),
                libc::IN_CREATE | libc::IN_MOVED_TO | libc::IN_ATTRIB,
            )
        }
    };
    if notify < 0 || watch < 0 {
        return ExitCode::from(1);
    }
    // SAFETY: notify is a valid fd; F_SETFL with O_NONBLOCK takes no pointers. Draining the queue must not block.
    unsafe { libc::fcntl(notify, libc::F_SETFL, libc::O_NONBLOCK) };

    let mut devices: Vec<Device> = Vec::with_capacity(MAX_DEVICES);
    scan(&mut devices);
    if devices.is_empty() {
        // No keyboard reachable: the caller must see the failure now.
        return ExitCode::from(1);
    }

    loop {
        let mut fds = Vec::with_capacity(devices.len() + 1);
        fds.push(libc::pollfd {
            fd: notify,
            events: libc::POLLIN,
            revents: 0,
        });
        fds.extend(devices.iter().map(|d| libc::pollfd {
            fd: d.fd(),
            events: libc::POLLIN,
            revents: 0,
        }));

        // SAFETY: fds is a valid slice of pollfd for the duration of the call.
        let rc = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
        if rc < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return ExitCode::from(1);
        }

        // New keyboard plugged in: drain the notifications and rescan.
        if fds[0].revents & libc::POLLIN != 0 {
            let mut buf = [0u8; 4096];
            // SAFETY: buf is writable for its full length.
            while unsafe { libc::read(notify, buf.as_mut_ptr().cast(), buf.len()) } > 0 {}
            scan(&mut devices);
        }

        for pfd in &fds[1..] {
            if pfd.revents == 0 {
                continue;
            }
            // Look the device up by fd: earlier closures in this cycle may have shifted positions.
            let Some(pos) = devices.iter().position(|d| d.fd() == pfd.fd) else {
                continue;
            };
            let mut buf = [0u8; READ_BYTES];
            // SAFETY: buf is writable for READ_BYTES bytes, the length passed.
            let got = unsafe { libc::read(pfd.fd, buf.as_mut_ptr().cast(), buf.len()) };
            let errno = io::Error::last_os_error().raw_os_error();
            // Device unplugged (ENODEV) or otherwise gone: drop it; inotify brings the next one.
            let gone = if got < 0 {
                errno != Some(libc::EAGAIN) && errno != Some(libc::EINTR)
            } else {
                got == 0
            };
            if gone {
                devices.remove(pos);
            } else if got > 0 {
                // Partial events at the end of a read are ignored.
                let (events, _partial) = buf[..got as usize].as_chunks::<EVENT_SIZE>();
                for chunk in events {
                    // SAFETY: chunk holds EVENT_SIZE initialised bytes and InputEvent is plain integers in repr(C), so any bit pattern is valid; read_unaligned tolerates the byte buffer's alignment.
                    let ev =
                        unsafe { std::ptr::read_unaligned(chunk.as_ptr().cast::<InputEvent>()) };
                    if ev.kind != EV_KEY || ev.code >= BTN_MISC {
                        continue; // combo devices: mouse buttons never click
                    }
                    // Auto-repeat (value 2) and releases (value 0) stay silent.
                    if ev.value == 1 {
                        emit(key_index(ev.code));
                    }
                }
            }
        }
    }
}
