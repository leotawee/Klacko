//! Preferences in the standard NSUserDefaults under `enabled`, `volume`, `pack` and `lastVersion`.
//! The standard domain of a bundled app is its bundle id, so the values persist across app
//! updates.

use objc2::runtime::AnyObject;
use objc2_foundation::{NSString, NSUserDefaults};

/// Default volume (0–1) when no value is stored.
pub const DEFAULT_VOLUME: f64 = 0.4;

fn defaults() -> objc2::rc::Retained<NSUserDefaults> {
    NSUserDefaults::standardUserDefaults()
}

fn has(key: &str) -> bool {
    defaults().objectForKey(&NSString::from_str(key)).is_some()
}

/// Reads a Bool, defaulting to `default` when the key is unset.
pub fn bool_or(key: &str, default: bool) -> bool {
    if !has(key) {
        return default;
    }
    defaults().boolForKey(&NSString::from_str(key))
}

/// Reads a Double, defaulting to `default` when the key is unset.
pub fn double_or(key: &str, default: f64) -> f64 {
    if !has(key) {
        return default;
    }
    defaults().doubleForKey(&NSString::from_str(key))
}

/// Reads a String, or `None` when the key is unset or holds a non-string value.
pub fn string(key: &str) -> Option<String> {
    defaults()
        .stringForKey(&NSString::from_str(key))
        .map(|s| s.to_string())
}

pub fn set_bool(key: &str, value: bool) {
    defaults().setBool_forKey(value, &NSString::from_str(key));
}

pub fn set_double(key: &str, value: f64) {
    defaults().setDouble_forKey(value, &NSString::from_str(key));
}

pub fn set_string(key: &str, value: &str) {
    let value = NSString::from_str(value);
    let value: &AnyObject = &value;
    // SAFETY: `setObject:forKey:` takes an object (here an NSString) and an NSString key; both
    // outlive the call.
    unsafe { defaults().setObject_forKey(Some(value), &NSString::from_str(key)) };
}

/// The volume (0–1) the user chose, default 0.4.
pub fn volume() -> f64 {
    double_or("volume", DEFAULT_VOLUME)
}

/// Whether the thock is switched on, default true.
pub fn enabled() -> bool {
    bool_or("enabled", true)
}

/// Whether `key` has a stored value; a missing bool would otherwise read as `false`.
pub fn has_key(key: &str) -> bool {
    has(key)
}
