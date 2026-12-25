#[cfg(target_os = "macos")]
fn main() {
    std::process::exit(klacko_mac_engine::selftest(None));
}

#[cfg(not(target_os = "macos"))]
fn main() {}
