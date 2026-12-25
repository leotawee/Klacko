// klacko-keys — the only privileged piece of Klacko (setgid `input`, mode 2755).
//
// Opens every /dev/input/event* that looks like a keyboard, read-only, never EVIOCGRAB (a
// grabbed helper would swallow keys from the user), and follows hotplug with inotify.
//
// It writes exactly one byte to stdout per key press: 0 for an ordinary key, else the index
// of a special sound (the protocol shared with klacko). It must never write key codes, device
// names or anything else, so a program running it cannot learn which letters were typed.
// Auto-repeat and releases are silent: a held key sounds once. Exits when its stdout reader
// goes away.
//
// Libc only: no configuration files, no environment variables, no arguments that change what
// it opens — every open is hardcoded to /dev/input/event*.

#[cfg(target_os = "linux")]
mod keyboard;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    // Arguments are ignored by design: nothing may change what opens.
    keyboard::run()
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("klacko-keys runs on Linux only");
    std::process::ExitCode::FAILURE
}
