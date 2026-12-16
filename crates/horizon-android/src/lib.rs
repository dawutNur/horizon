//! Horizon on Android: the native library a `NativeActivity` loads (docs/android.md).
//!
//! `android_main` runs on the thread android-activity gives it. It hands the activity to the game,
//! makes the app's external files folder (`Android/data/<package>/files`) the game folder, where a
//! player copies resources, saves and packs over USB, and starts the same entry point as the
//! desktop executable. Android destroys the window when the app leaves the foreground: the
//! renderer lets go of its surface on winit's `suspended` and makes a new one on `resumed`.
#![cfg(target_os = "android")]

mod multicast;

use std::path::{Path, PathBuf};
use winit::platform::android::activity::AndroidApp;

/// Identifies the library as the game, as the desktop executable's mark does.
static GAME_IDENTITY: [u8; horizon_game::GAME_IDENTITY.len()] = horizon_game::GAME_IDENTITY;

/// The entry android-activity's glue calls once the activity is created.
// SAFETY: android-activity's glue declares `android_main` with this signature and calls it once,
// on its own thread; nothing else in the library defines the symbol.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("Horizon"),
    );
    std::panic::set_hook(Box::new(|info| log::error!("{info}")));
    if let Some(dir) = game_folder(&app) {
        prepare_folders(&dir);
    }
    multicast::hold_multicast_lock(app.vm_as_ptr(), app.activity_as_ptr());
    horizon_game::set_android_app(app);
    horizon_game::run_main(|| {
        std::hint::black_box(&GAME_IDENTITY);
        horizon_game::main();
    });
}

/// The game folder: the app's external files folder, which a file manager or USB reaches, else
/// its internal one.
fn game_folder(app: &AndroidApp) -> Option<PathBuf> {
    app.external_data_path()
        .or_else(|| app.internal_data_path())
}

/// Runs the game in `dir` as the launcher does on desktop (the working directory), with its logs
/// and crash reports there too.
fn prepare_folders(dir: &Path) {
    if let Err(e) = std::fs::create_dir_all(dir) {
        log::warn!(
            "Horizon: the game folder {} could not be made: {e}",
            dir.display()
        );
        return;
    }
    if let Err(e) = std::env::set_current_dir(dir) {
        log::warn!(
            "Horizon: the game folder {} could not be entered: {e}",
            dir.display()
        );
        return;
    }
    // SAFETY: android_main runs before the game starts any thread, so nothing reads the
    // environment while it changes.
    unsafe {
        std::env::set_var("HORIZON_HOME", dir);
        std::env::set_var("HOME", dir);
    }
}
