//! Maps key names to the special sound indexes the engines share. Index 0 is an ordinary
//! key; 1..=14 are the special sounds in a fixed order, and 15 (`fn`) exists on macOS only.
//! Shift, control, option and command each cover both physical keys under one index.

/// Index of the sound named `name` (a WAV file stem), or 0 when it is not a special key.
pub fn index_of_name(name: &str) -> u8 {
    const NAMES: [(&str, u8); 14] = [
        ("space", 1),
        ("return", 2),
        ("tab", 3),
        ("delete", 4),
        ("escape", 5),
        ("left", 6),
        ("right", 7),
        ("up", 8),
        ("down", 9),
        ("shift", 10),
        ("control", 11),
        ("option", 12),
        ("command", 13),
        ("capslock", 14),
    ];
    let same = |a: &str, b: &str| {
        if cfg!(target_os = "windows") {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    if cfg!(target_os = "macos") && same(name, "fn") {
        return 15;
    }
    NAMES
        .iter()
        .find(|(n, _)| same(n, name))
        .map_or(0, |&(_, i)| i)
}

/// Modifier keys stay silent unless a sound file with their name exists.
pub fn is_modifier(index: u8) -> bool {
    (10..=15).contains(&index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_map_to_fixed_indexes() {
        assert_eq!(index_of_name("space"), 1);
        assert_eq!(index_of_name("return"), 2);
        assert_eq!(index_of_name("tab"), 3);
        assert_eq!(index_of_name("delete"), 4);
        assert_eq!(index_of_name("escape"), 5);
        assert_eq!(index_of_name("left"), 6);
        assert_eq!(index_of_name("right"), 7);
        assert_eq!(index_of_name("up"), 8);
        assert_eq!(index_of_name("down"), 9);
        assert_eq!(index_of_name("shift"), 10);
        assert_eq!(index_of_name("control"), 11);
        assert_eq!(index_of_name("option"), 12);
        assert_eq!(index_of_name("command"), 13);
        assert_eq!(index_of_name("capslock"), 14);
    }

    #[test]
    fn ordinary_names_are_zero() {
        assert_eq!(index_of_name("nk creams"), 0);
        assert_eq!(index_of_name(""), 0);
    }

    #[test]
    fn modifiers_are_10_to_15_including_fn() {
        assert!((10..=15).all(is_modifier));
        assert!(!is_modifier(9) && !is_modifier(16));
    }
}
