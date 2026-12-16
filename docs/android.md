# Android

Horizon runs on Android as a `NativeActivity` app: no Java of its own, the game's native library and its event loop
on winit's `android-native-activity` backend. This is early support: arm64-v8a only, Vulkan (or OpenGL ES 3)
through wgpu, no touch controls yet beyond what winit turns into pointer events.

## Pieces

| Piece | What it does |
|---|---|
| `crates/horizon-android` | The cdylib `libhorizon_android.so`. Its `android_main` makes the app's external files folder the game folder, hands the activity to the game (`horizon_game::set_android_app`) and calls `horizon_game::main`, the same entry point as the desktop executable. Platform layer. |
| `horizon_client::window::event_loop` | Every winit event loop the game opens; on Android it runs on the activity given by `set_android_app`. |
| `Renderer::lose_surface` / `regain_surface` | Android destroys the native window when the app leaves the foreground: the event-loop handlers let go of the surface on winit's `suspended` and make a new one on `resumed`. Frames in between are refused as `Suspended`. |
| `packaging/android` | The Gradle app: manifest, icon, R8 and resource shrinking, a compressed native library. |
| `tools/android_apk.py` | Builds the library with the NDK's clang (Cargo profile `android`: fat LTO, one codegen unit, symbols stripped) and the APK with Gradle. |
| `.github/workflows/android.yml` | The same on GitHub's runners; the APK is the run's `horizon-android-apk` artifact. |

Desktop-only parts stay off on Android: the DualSense/Xbox HID output (`hidapi` needs libusb there), the clipboard's
`arboard`, the launcher's holder and runtime leases.

## Build

```sh
rustup target add aarch64-linux-android
export ANDROID_NDK_HOME=~/Android/Sdk/ndk/27.2.12479018 ANDROID_HOME=~/Android/Sdk
python3 tools/android_apk.py --check   # cargo check only
python3 tools/android_apk.py           # packaging/android/app/build/outputs/apk/release/app-release.apk
adb install -r packaging/android/app/build/outputs/apk/release/app-release.apk
```

Or run the `android` workflow (`gh workflow run android --ref <branch>`) and download the artifact. The release APK
is signed with the debug key unless `HORIZON_ANDROID_KEYSTORE`, `HORIZON_ANDROID_KEYSTORE_PASSWORD`,
`HORIZON_ANDROID_KEY_ALIAS` and `HORIZON_ANDROID_KEY_PASSWORD` name a release key.

## Playing

The game folder is `Android/data/dev.horizon.game/files/` (reachable over USB). Saves, `options.txt`, packs, logs and
crash reports go there. The game needs prepared 26.3 resources: copy a `horizon-resources-*.zip` bundle
([mobile-resources.md](mobile-resources.md)) into that folder and the game imports it at its next start; without
resources it shows the missing resources screen. `adb logcat -s Horizon` shows the game's log.

## Known gaps

- The android_main thread has Rust's default 2 MiB stack: the guest stack the WebAssembly mods need is not set up
  (`horizon-guest-stack` switches stacks only on x86_64 macOS), so content mods with code are not expected to run.
- winit creates one event loop per process on Android: a start that would open a second one (the missing resources
  screen followed by the game) needs the app restarted.
