#![windows_subsystem = "windows"]

fn main() {
    // There is no console: leave the reason of a crash next to the settings.
    std::panic::set_hook(Box::new(|p| {
        let _ = std::fs::write(
            poe2_lite_overlay::store::dir().join("crash.log"),
            p.to_string(),
        );
    }));
    poe2_lite_overlay::win::run();
}
