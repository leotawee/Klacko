//! Settings window controls: heading, status row, sound rows, login row, buttons, and the top-right
//! close and info buttons. The parts live in `actions` (targets and the handler), `anim` (the
//! spinner and typing timers) and `layout` (rows and stacks).

mod actions;
mod anim;
mod layout;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{
    NSButton, NSLayoutAttribute, NSPopUpButton, NSSlider, NSStackView, NSTextField, NSView,
    NSWindowWillCloseNotification,
};
use objc2_foundation::{NSEdgeInsets, NSNotificationCenter, NSPoint, NSSize, NSString};

pub use actions::{Act, set_handler};
pub(crate) use layout::stack;

use crate::settings::{self, EngineState, PANEL_HEIGHT, PANEL_WIDTH, Panel};
use crate::{paths, prefs, theme};
use actions::ActionTarget;
use klacko_core::packs;

/// The settings window: its controls. Build with `Settings::build`.
pub struct Settings {
    pub window: Retained<Panel>,
    pub status_mark: Retained<NSTextField>,
    pub status_text: Retained<NSTextField>,
    pub access_row: Retained<NSStackView>,
    pub enable: Retained<NSButton>,
    pub slider: Retained<NSSlider>,
    pub volume_label: Retained<NSTextField>,
    pub pack_popup: Retained<NSPopUpButton>,
    pub more_popup: Retained<NSPopUpButton>,
    pub spinner: Retained<NSTextField>,
    pub logo: Retained<NSTextField>,
    pub notice: Retained<NSTextField>,
    pub update_text: Retained<NSTextField>,
    pub update_button: Retained<NSButton>,
    pub login: Retained<NSButton>,
    pub sound_rows: Vec<Retained<NSStackView>>,
    root: Retained<NSStackView>,
    _target: Retained<ActionTarget>,
}

impl Settings {
    /// Builds the window with its sections in display order. Nothing is shown yet.
    pub fn build(mtm: MainThreadMarker, version: &str) -> Settings {
        let target = ActionTarget::create(mtm);

        let enable = theme::checkbox(mtm, "play sound when i type");
        let slider = theme::square_slider(mtm);
        let volume_label = theme::label(mtm, "", &theme::dim(), 12.0, false);
        let pack_popup = NSPopUpButton::new(mtm);
        let more_popup = NSPopUpButton::new(mtm);
        theme::popup(&pack_popup);
        theme::popup(&more_popup);
        more_popup.setPullsDown(true);
        let spinner = theme::label(mtm, "", &theme::dim(), 12.0, false);
        let notice = theme::label(mtm, "", &theme::dim(), 12.0, false);
        // `notice` stays hidden until `say` sets its text.
        notice.setHidden(true);
        let update_text = theme::label(
            mtm,
            &format!("version {version}"),
            &theme::dim(),
            12.0,
            false,
        );
        let update_button = theme::button(mtm, "check for updates");
        let login = theme::checkbox(mtm, "start Klacko at login");
        let privacy = theme::button(mtm, "open privacy settings");
        let reveal = theme::button(mtm, "show Klacko in finder");
        let folder = theme::button(mtm, "show sounds folder");
        let quit = theme::button(mtm, "quit Klacko");
        let close = theme::button(mtm, "x");
        let info = theme::button(mtm, "i");

        actions::wire(&enable, &target, sel!(enableChanged:));
        actions::wire(&slider, &target, sel!(sliderMoved:));
        actions::wire(&pack_popup, &target, sel!(packChanged:));
        actions::wire(&more_popup, &target, sel!(downloadChosen:));
        actions::wire(&login, &target, sel!(loginChanged:));
        actions::wire(&privacy, &target, sel!(openPrivacy:));
        actions::wire(&reveal, &target, sel!(revealThock:));
        actions::wire(&folder, &target, sel!(showFolder:));
        actions::wire(&quit, &target, sel!(quit:));
        actions::wire(&update_button, &target, sel!(updatePressed:));
        actions::wire(&close, &target, sel!(closePanel:));
        actions::wire(&info, &target, sel!(showInfo:));
        layout::fill_more(&more_popup);

        // `[ ]` is bold at the default label size, 13.
        let status_mark = theme::label(mtm, "[ ]", &theme::fg(), 13.0, true);
        let status_text = theme::label(mtm, "off", &theme::dim(), 12.0, false);
        let logo_title = theme::label(mtm, "Klacko", &theme::fg(), 20.0, true);
        let logo_sub = theme::label(
            mtm,
            "typing sound · monkeytype style",
            &theme::dim(),
            11.0,
            false,
        );
        // The title stack sets no spacing, so it keeps the NSStackView default of 8.
        let titles = stack(true, &[&logo_title, &logo_sub], 8.0);
        titles.setAlignment(NSLayoutAttribute::Leading);
        let logo = theme::keyboard_label(mtm, &theme::logo_frame(0));
        let heading = stack(false, &[&logo, &titles], 16.0);
        heading.setAlignment(NSLayoutAttribute::CenterY);
        let status_row = stack(false, &[&status_mark, &status_text], 8.0);
        layout::wide(&status_row);
        // The step labels take the foreground colour.
        let step1 = theme::label(mtm, "1. press the white button", &theme::fg(), 12.0, false);
        let step2 = theme::label(mtm, "2. switch on Klacko", &theme::fg(), 12.0, false);
        theme::primary(&privacy);
        // The access row sets no spacing, so it keeps the NSStackView default of 8.
        let access_row = stack(true, &[&step1, &step2, &privacy, &reveal], 8.0);
        access_row.setAlignment(NSLayoutAttribute::Leading);

        let spacer = NSView::new(mtm);
        let buttons = stack(false, &[&folder, &spacer, &quit], 8.0);
        layout::wide(&buttons);
        let updates = stack(
            false,
            &[&update_text, &NSView::new(mtm), &update_button],
            8.0,
        );
        layout::wide(&updates);

        let volume_row = layout::row(mtm, "volume", &slider, Some(&volume_label));
        let pack_row = layout::row(mtm, "sound pack", &pack_popup, None);
        let more_row = layout::row(mtm, "get more", &more_popup, Some(&spinner));

        let root = stack(
            true,
            &[
                &heading,
                &layout::separator(),
                &status_row,
                &access_row,
                &enable,
                &volume_row,
                &pack_row,
                &more_row,
                &notice,
                &layout::separator(),
                &login,
                &updates,
                &buttons,
            ],
            12.0,
        );
        root.setAlignment(NSLayoutAttribute::Leading);
        root.setEdgeInsets(NSEdgeInsets {
            top: 20.0,
            left: 24.0,
            bottom: 20.0,
            right: 24.0,
        });

        let window = settings::new_panel(mtm, PANEL_WIDTH, PANEL_HEIGHT);
        window.setTitle(&NSString::from_str("Klacko Settings"));
        let target_obj: &AnyObject = &target;
        let window_obj: &AnyObject = &window;
        // SAFETY: the centre keeps no reference to the observer; `target` lives as long as `Settings`.
        unsafe {
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                target_obj,
                sel!(windowClosed:),
                Some(NSWindowWillCloseNotification),
                Some(window_obj),
            );
        }

        let content = window
            .contentView()
            .expect("the settings panel has a content view");
        content.addSubview(&root);
        content.addSubview(&close);
        content.addSubview(&info);
        root.setTranslatesAutoresizingMaskIntoConstraints(false);
        close.setTranslatesAutoresizingMaskIntoConstraints(false);
        info.setTranslatesAutoresizingMaskIntoConstraints(false);
        // Fill the content view. The constraints pin each edge to the matching content anchor.
        root.topAnchor()
            .constraintEqualToAnchor(&content.topAnchor())
            .setActive(true);
        root.leadingAnchor()
            .constraintEqualToAnchor(&content.leadingAnchor())
            .setActive(true);
        root.widthAnchor()
            .constraintEqualToConstant(PANEL_WIDTH)
            .setActive(true);
        // Close is top-right, 14 pt in; the info button sits 8 pt left of it.
        close
            .trailingAnchor()
            .constraintEqualToAnchor_constant(&content.trailingAnchor(), -14.0)
            .setActive(true);
        close
            .topAnchor()
            .constraintEqualToAnchor_constant(&content.topAnchor(), 14.0)
            .setActive(true);
        info.trailingAnchor()
            .constraintEqualToAnchor_constant(&close.leadingAnchor(), -8.0)
            .setActive(true);
        info.topAnchor()
            .constraintEqualToAnchor(&close.topAnchor())
            .setActive(true);
        window.center();

        Settings {
            window,
            status_mark,
            status_text,
            access_row,
            enable,
            slider,
            volume_label,
            pack_popup,
            more_popup,
            spinner,
            logo,
            notice,
            update_text,
            update_button,
            login,
            sound_rows: vec![volume_row, pack_row, more_row],
            root,
            _target: target,
        }
    }

    /// Writes the status row for `state` and dims the sound rows while permission is missing.
    pub fn set_status(&self, state: EngineState) {
        let (mark, text, privacy) = settings::status(state);
        self.status_mark.setStringValue(&NSString::from_str(mark));
        self.status_text.setStringValue(&NSString::from_str(text));
        self.access_row.setHidden(!privacy);
        self.gate(state == EngineState::NeedsPermission);
    }

    /// Dims the sound rows and disables the slider and the download menu while `waiting`.
    fn gate(&self, waiting: bool) {
        let alpha = if waiting { 0.35 } else { 1.0 };
        for row in &self.sound_rows {
            row.setAlphaValue(alpha);
        }
        self.slider.setEnabled(!waiting);
        self.pack_popup
            .setEnabled(!waiting && self.pack_popup.numberOfItems() > 0);
        self.more_popup.setEnabled(!waiting);
        self.fit();
    }

    /// Shows `text` in the notice line, hiding it when empty.
    pub fn say(&self, text: &str) {
        self.notice.setStringValue(&NSString::from_str(text));
        self.notice.setHidden(text.is_empty());
        self.fit();
    }

    /// Sets the update line and its button title, padded with a space on each side.
    pub fn show_update(&self, text: &str, button: &str) {
        self.update_text.setStringValue(&NSString::from_str(text));
        self.update_button
            .setTitle(&NSString::from_str(&format!(" {button} ")));
        self.fit();
    }

    /// Starts (`true`) or stops (`false`) the spinner beside "get more". The stop clears the mark.
    pub fn spin(&self, on: bool) {
        if on {
            anim::start_spinner(&self.spinner, &self._target);
        } else if let Some(label) = anim::stop(&anim::SPIN) {
            label.setStringValue(&NSString::from_str(""));
        }
    }

    /// Starts (`true`) or stops (`false`) the logo's typing.
    pub fn set_typing(&self, on: bool) {
        if on {
            anim::start_typing(&self.logo, &self._target);
        } else {
            anim::stop(&anim::TYPING);
        }
    }

    /// Writes the volume label from the slider value (0–100).
    pub fn set_volume_label(&self, slider: f64) {
        let text = format!("{}%", settings::volume_percent(slider));
        self.volume_label.setStringValue(&NSString::from_str(&text));
    }

    /// Re-reads every control from the preferences and the engine state.
    pub fn refresh(&self, state: EngineState, login_on: bool, downloading: bool) {
        if !downloading {
            self.reload_packs(None);
        }
        let volume = prefs::volume();
        self.enable.setState(isize::from(prefs::enabled()));
        self.slider.setDoubleValue(volume * 100.0);
        self.login.setState(isize::from(login_on));
        self.set_volume_label(volume * 100.0);
        self.set_status(state);
    }

    /// Refills the pack popup from the packs folder and selects `select`, else the saved pack.
    /// Writes the selection back when it differs from the saved pack.
    pub fn reload_packs(&self, select: Option<&str>) {
        let installed = packs::list(&paths::packs_dir());
        let popup = &self.pack_popup;
        popup.removeAllItems();
        for folder in &installed {
            popup.addItemWithTitle(&NSString::from_str(&packs::title(folder)));
            if let Some(item) = popup.lastItem() {
                let folder_name = NSString::from_str(folder);
                let folder_obj: &AnyObject = &folder_name;
                // SAFETY: `setRepresentedObject:` retains the folder name it is given, on the main thread.
                unsafe { item.setRepresentedObject(Some(folder_obj)) };
            }
        }
        popup.setEnabled(!installed.is_empty());
        if installed.is_empty() {
            return;
        }
        let saved = prefs::string("pack");
        let wanted = select
            .map(str::to_string)
            .or_else(|| saved.clone())
            .or_else(|| installed.first().cloned());
        let index = wanted
            .and_then(|w| installed.iter().position(|f| *f == w))
            .unwrap_or(0);
        popup.selectItemAtIndex(index as isize);
        let selected = &installed[index];
        if saved.as_deref() != Some(selected.as_str()) {
            prefs::set_string("pack", selected);
        }
    }

    /// Puts the "get more" popup back on its download entry.
    pub fn reset_more(&self) {
        self.more_popup.selectItemAtIndex(0);
    }

    /// Resizes the window height to its content, keeping the top edge in place.
    pub fn fit(&self) {
        let content = self
            .window
            .contentView()
            .expect("the settings panel has a content view");
        content.layoutSubtreeIfNeeded();
        let frame = self.window.frame();
        let top = frame.origin.y + frame.size.height;
        let fitting = self.root.fittingSize();
        self.window
            .setContentSize(NSSize::new(PANEL_WIDTH, fitting.height));
        let height = self.window.frame().size.height;
        self.window
            .setFrameOrigin(NSPoint::new(frame.origin.x, top - height));
    }
}

#[cfg(test)]
mod tests {
    use super::actions::ActionTarget;
    use objc2::{ClassType, sel};

    /// Every selector the Settings controls and timers send must be implemented by the target,
    /// or that click or tick is silently dropped at run time.
    #[test]
    fn action_target_implements_every_selector_it_is_sent() {
        let class = ActionTarget::class();
        for selector in [
            sel!(enableChanged:),
            sel!(sliderMoved:),
            sel!(packChanged:),
            sel!(downloadChosen:),
            sel!(loginChanged:),
            sel!(openPrivacy:),
            sel!(revealThock:),
            sel!(showFolder:),
            sel!(quit:),
            sel!(updatePressed:),
            sel!(closePanel:),
            sel!(showInfo:),
            sel!(spinTick:),
            sel!(logoStep:),
            sel!(windowClosed:),
        ] {
            assert!(class.responds_to(selector), "{selector:?}");
        }
    }
}
