//! Installs one online Monkeytype pack into the packs folder via `klacko_core::download`.

use std::path::Path;

/// Downloads online pack `index` (0-based into `klacko_core::packs::ONLINE`) into `packs_dir`.
/// Returns the number of sounds stored. Must run off the main thread (blocking network).
pub fn install(packs_dir: &Path, index: usize) -> Result<usize, String> {
    std::fs::create_dir_all(packs_dir).map_err(|e| e.to_string())?;
    klacko_core::download::download_pack(packs_dir, index, &mut crate::net::fetch_sound)
}
