// Child processes, always from an argv and never through a shell. Exit codes follow the C
// engine: 127 when the child could not start, -1 when it ended by a signal.

use std::ffi::OsStr;
use std::process::{Command, Stdio};

// Runs argv with stdout captured and stderr discarded. Returns the exit code and the stdout.
pub fn run_out<S: AsRef<OsStr>>(argv: &[S]) -> (i32, Vec<u8>) {
    match Command::new(&argv[0])
        .args(&argv[1..])
        .stderr(Stdio::null())
        .output()
    {
        Ok(out) => (out.status.code().unwrap_or(-1), out.stdout),
        Err(_) => (127, Vec::new()),
    }
}

// Runs argv with this process's stdio. Returns the exit code.
pub fn run_fg<S: AsRef<OsStr>>(argv: &[S]) -> i32 {
    match Command::new(&argv[0]).args(&argv[1..]).status() {
        Ok(status) => status.code().unwrap_or(-1),
        Err(_) => 127,
    }
}
