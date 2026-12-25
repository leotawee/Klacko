// klacko — system-wide keyboard sound for Linux, one unprivileged binary.
//
// `klacko run` is the engine: it spawns the setgid helper (klacko-keys, one byte per key press,
// see the protocol in klacko-keys) and mixes preloaded WAVs into the ALSA `default` device.
// Every other subcommand drives the engine through a small settings file, never touching audio.
//
// Exit codes: 1 general failure, 2 usage, 3 no pack.

mod control;
mod engine;
mod files;
mod spawn;
mod update;

use std::process::ExitCode;

use files::{REPO, VERSION};

pub(crate) fn usage() -> i32 {
    eprint!(
        "usage: klacko <command>\n\
         \x20 run             play sounds in the foreground\n\
         \x20 start | stop    run the engine in the background / stop it\n\
         \x20 on | off        enable or disable the sound (on also starts the engine)\n\
         \x20 status          what the engine is doing\n\
         \x20 volume [0-100]  show or set the volume\n\
         \x20 packs [-m]      list the installed packs (-m: one line per pack)\n\
         \x20 pack <name>     select a pack\n\
         \x20 download [name] list or install a Monkeytype sound pack\n\
         \x20 folder          print the packs folder\n\
         \x20 login on|off    start klacko at desktop login\n\
         \x20 update          check {REPO} for a newer version\n\
         \x20 -t              play every sound of the current pack\n\
         \x20 about | version\n"
    );
    2
}

// Joins the words after the command with single spaces, as `klacko pack nk creams` expects.
fn join_words(words: &[String]) -> String {
    words.join(" ")
}

fn run(args: &[String]) -> i32 {
    let Some(cmd) = args.first().map(String::as_str) else {
        return usage();
    };
    let rest = &args[1..];
    // Every command but the pure info ones reads or writes under HOME.
    if !matches!(cmd, "version" | "about") && !files::has_home() {
        eprintln!("klacko: HOME is not set");
        return 1;
    }
    match cmd {
        "run" => engine::run(),
        "start" => control::start(),
        "stop" => control::stop(),
        "on" => control::switch(true),
        "off" => control::switch(false),
        "status" => control::status(rest.first().is_some_and(|a| a == "-m")),
        "volume" => match rest {
            [] => control::volume(None),
            [value] => control::volume(Some(value)),
            _ => control::volume(None),
        },
        "packs" => control::list_packs(rest.first().is_some_and(|a| a == "-m")),
        "pack" => {
            if rest.is_empty() {
                return usage();
            }
            control::select_pack(&join_words(rest))
        }
        "download" => {
            if rest.is_empty() {
                control::download(None)
            } else {
                control::download(Some(&join_words(rest)))
            }
        }
        "folder" => control::folder(),
        "login" => match rest {
            [word] if word == "on" => control::login(true),
            [word] if word == "off" => control::login(false),
            _ => usage(),
        },
        "update" => update::update(rest),
        "-t" => engine::selftest(),
        "about" => {
            println!("Klacko {VERSION} — keyboard sounds for Linux\nmade by leotawee — {REPO}");
            0
        }
        "version" => {
            println!("{VERSION}");
            0
        }
        _ => usage(),
    }
}

fn main() -> ExitCode {
    // A closed stdout pipe (`klacko packs | head -n1`) must end the process quietly, not panic.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    ExitCode::from(run(&args) as u8)
}
