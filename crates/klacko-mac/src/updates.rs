//! The update flow: the scheduled and manual checks, the install on a thread, the relaunch and the
//! update line in Settings.

use std::path::Path;
use std::process::Command;
use std::thread;

use objc2_foundation::NSString;

use crate::app::{App, Event, app_bundle, post};
use crate::appkit;
use crate::updater::{self, Answer};
use crate::{about, paths, prefs};

impl App {
    /// Only an installed copy updates itself; a build folder or a disk image is left alone.
    /// The first check runs 10 s after launch, then once a day.
    pub(crate) fn schedule_updates(&self) {
        let folder = app_bundle().parent().map(Path::to_path_buf);
        let eligible = folder.is_some_and(|f| {
            f == Path::new("/Applications") || f == paths::home().join("Applications")
        });
        if eligible {
            self.next_check.set(Some(self.clock.get() + 10));
        }
    }

    /// The first launch of a new version opens Settings, so an update does not end hidden in the
    /// menu bar.
    pub(crate) fn show_after_update(&self) {
        let version = about::short_version();
        if prefs::string("lastVersion").as_deref() == Some(version.as_str()) {
            return;
        }
        prefs::set_string("lastVersion", &version);
        self.open_settings();
    }

    /// Looks for a newer release on a thread.
    pub(crate) fn check_for_updates(&self, asked: bool) {
        if self.updating.get() {
            return;
        }
        if asked {
            self.report("checking for updates…");
        }
        let app = app_bundle();
        thread::spawn(move || {
            objc2::rc::autoreleasepool(|_| {
                let answer = updater::check(&app);
                post(Event::Checked(answer, asked));
            });
        });
    }

    /// Applies the result of a check.
    pub(crate) fn checked(&self, answer: Answer, asked: bool) {
        match answer {
            Answer::Failed => {
                if asked {
                    self.report("could not check for updates");
                }
            }
            Answer::Current => {
                if asked {
                    self.report("you have the latest version");
                }
            }
            Answer::Newer(release) => {
                let announced = self
                    .pending
                    .borrow()
                    .as_ref()
                    .is_some_and(|p| p.version == release.version);
                let version = release.version.clone();
                *self.pending.borrow_mut() = Some(release);
                if let Some(menu) = self.menu.get() {
                    menu.update_item
                        .setTitle(&NSString::from_str(&format!("Update to {version}…")));
                }
                self.report(&format!("version {version} is available"));
                if asked || !announced {
                    self.prompt_update();
                }
            }
        }
    }

    /// The Settings button and the menu item: install what is known, else look.
    pub(crate) fn update_pressed(&self) {
        if self.pending.borrow().is_none() {
            self.check_for_updates(true);
        } else {
            self.prompt_update();
        }
    }

    fn prompt_update(&self) {
        if self.updating.get() {
            return;
        }
        let Some((version, zip, signature)) = self
            .pending
            .borrow()
            .as_ref()
            .map(|r| (r.version.clone(), r.zip.clone(), r.signature.clone()))
        else {
            return;
        };
        let answer = appkit::alert(
            self.mtm,
            &format!("Klacko {version} is available"),
            "Klacko downloads it, installs it and restarts.",
            &["Update", "Later"],
        );
        if answer == 0 {
            self.install(version, zip, signature);
        }
    }

    /// Downloads both files and installs on a thread.
    fn install(&self, version: String, zip: String, signature: String) {
        self.updating.set(true);
        self.report(&format!("downloading {version}…"));
        let app = app_bundle();
        thread::spawn(move || {
            objc2::rc::autoreleasepool(|_| {
                let ok = match (updater::download(&zip), updater::download(&signature)) {
                    (Some(data), Some(sig)) => updater::install(&data, &sig, &app),
                    _ => false,
                };
                post(Event::Installed(ok, version));
            });
        });
    }

    /// Applies the result of an install: relaunch on success, else say so and offer the download.
    pub(crate) fn installed(&self, ok: bool, version: &str) {
        self.updating.set(false);
        if ok {
            self.relaunch();
        } else {
            self.update_failed(version);
        }
    }

    fn update_failed(&self, version: &str) {
        self.report(&format!("could not install {version}"));
        let answer = appkit::alert(
            self.mtm,
            "The update could not be installed",
            &format!("Download Klacko {version} from GitHub and install it yourself."),
            &["Open downloads", "Cancel"],
        );
        if answer == 0 {
            appkit::open_url(paths::RELEASES);
        }
    }

    /// Starts the helper that waits for this process to exit and then opens the bundle, then quits.
    fn relaunch(&self) {
        let spawned = Command::new("/bin/sh")
            .arg("-c")
            .arg("while kill -0 \"$0\" 2>/dev/null; do sleep 0.2; done; open \"$1\"")
            .arg(std::process::id().to_string())
            .arg(app_bundle())
            .spawn();
        if spawned.is_ok() {
            appkit::terminate(self.mtm);
        }
    }

    /// Shows `text` on the update line of Settings, with the button for the pending release.
    fn report(&self, text: &str) {
        let button = self.pending.borrow().as_ref().map_or_else(
            || "check for updates".to_string(),
            |r| format!("update to {}", r.version),
        );
        self.settings().show_update(text, &button);
    }
}
