#![windows_subsystem = "windows"]

use poe2_lite_overlay::update;

fn main() {
    // The updater asks a fresh download who it is before trusting it.
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some(update::EXPECT) {
        let same = args.next().as_deref() == Some(update::VERSION);
        std::process::exit(i32::from(!same));
    }
    // There is no console: leave the reason of a crash in the local cache
    // (not Documents, so paths with the user name stay out of OneDrive).
    std::panic::set_hook(Box::new(|p| {
        let _ = std::fs::write(
            poe2_lite_overlay::store::cache().join("crash.log"),
            p.to_string(),
        );
    }));
    poe2_lite_overlay::win::run();
}
