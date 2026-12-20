//! Luau must be built with `LUA_USE_LONGJMP`: its default C++ exceptions end the process where
//! Rust aborts on panic, as Rufin's release and Android builds do, at the first script error.
//! The flag reaches Luau's own build through `LUAU_CXXFLAGS`, which `.cargo/config.toml` sets
//! for a build from the checkout and `cmake/RufinCargo.cmake` for a packaged one. A build that
//! lost it stops here instead of shipping.

fn main() {
    // `plugins::LEVEL` is the newest level of the plugin API `levels.toml` records.
    println!("cargo:rerun-if-changed=levels.toml");
    let levels = std::fs::read_to_string("levels.toml").expect("crates/plugins/levels.toml");
    let level = (levels.lines())
        .filter_map(|line| line.trim().strip_prefix("number = "))
        .filter_map(|number| number.trim().parse::<u32>().ok())
        .max()
        .expect("levels.toml records a level");
    println!("cargo:rustc-env=RUFIN_PLUGIN_LEVEL={level}");

    println!("cargo:rerun-if-env-changed=LUAU_CXXFLAGS");
    let flags = std::env::var("LUAU_CXXFLAGS").unwrap_or_default();
    assert!(
        flags.contains("LUA_USE_LONGJMP"),
        "LUAU_CXXFLAGS must hold -DLUA_USE_LONGJMP=1 (it is {flags:?}): see .cargo/config.toml"
    );
}
