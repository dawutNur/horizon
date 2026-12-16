#!/usr/bin/env python3
"""Build the Android APK (docs/android.md): the game's native library for arm64-v8a with the NDK's clang, then
packaging/android with Gradle.

    python3 tools/android_apk.py                 # release APK: the `android` Cargo profile, R8, signed with the debug key
    python3 tools/android_apk.py --check         # only `cargo check` the library for Android
    python3 tools/android_apk.py --debug         # a debug library (quicker to build, much larger)

Needs ANDROID_NDK_HOME (or ANDROID_NDK_ROOT / ANDROID_NDK_LATEST_HOME), ANDROID_HOME for Gradle, the Rust target
(`rustup target add aarch64-linux-android`) and `gradle` on PATH (or GRADLE). The APK lands in
packaging/android/app/build/outputs/apk/<release|debug>/.
"""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent
APP = ROOT / "packaging" / "android"
TARGET = "aarch64-linux-android"
ABI = "arm64-v8a"
# The lowest Android the APK installs on (minSdk in packaging/android/app/build.gradle.kts).
API = 26
LIB = "libhorizon_android.so"


def ndk_home():
    for key in ("ANDROID_NDK_HOME", "ANDROID_NDK_ROOT", "ANDROID_NDK_LATEST_HOME"):
        value = os.environ.get(key)
        if value and Path(value).is_dir():
            return Path(value)
    sys.exit("android_apk: set ANDROID_NDK_HOME to an Android NDK (r27 or newer)")


def toolchain_env(ndk):
    """Cargo and cc-rs pointed at the NDK's clang for the target, as cargo-ndk would."""
    host = {"linux": "linux-x86_64", "darwin": "darwin-x86_64", "win32": "windows-x86_64"}[sys.platform]
    bin_dir = ndk / "toolchains" / "llvm" / "prebuilt" / host / "bin"
    suffix = ".cmd" if sys.platform == "win32" else ""
    clang = bin_dir / f"{TARGET}{API}-clang{suffix}"
    if not clang.exists():
        sys.exit(f"android_apk: {clang} is missing: is {ndk} an NDK?")
    key = TARGET.replace("-", "_")
    env = dict(os.environ)
    env.update({
        f"CC_{key}": str(clang),
        f"CXX_{key}": str(bin_dir / f"{TARGET}{API}-clang++{suffix}"),
        f"AR_{key}": str(bin_dir / "llvm-ar"),
        f"CARGO_TARGET_{key.upper()}_LINKER": str(clang),
        "ANDROID_NDK_HOME": str(ndk),
    })
    return env


def run(command, env=None, cwd=ROOT):
    print("+", " ".join(str(part) for part in command), flush=True)
    subprocess.run(command, check=True, env=env, cwd=cwd)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", action="store_true", help="only cargo check the library for Android")
    parser.add_argument("--debug", action="store_true", help="a debug library and a debug APK")
    args = parser.parse_args()

    env = toolchain_env(ndk_home())
    cargo = ["cargo", "check" if args.check else "build", "-p", "horizon-android", "--target", TARGET]
    profile = "debug" if args.debug else "android"
    if not args.debug:
        cargo += ["--profile", profile]
    run(cargo, env)
    if args.check:
        return

    built = ROOT / "target" / TARGET / profile / LIB
    libs = APP / "app" / "src" / "main" / "jniLibs" / ABI
    libs.mkdir(parents=True, exist_ok=True)
    shutil.copy2(built, libs / LIB)
    print(f"android_apk: {LIB}: {built.stat().st_size / 1e6:.1f} MB", flush=True)

    gradle = os.environ.get("GRADLE") or shutil.which("gradle")
    if not gradle:
        sys.exit("android_apk: gradle is not on PATH (or set GRADLE)")
    task = "assembleDebug" if args.debug else "assembleRelease"
    run([gradle, "--no-daemon", "-p", str(APP), task], env)
    kind = "debug" if args.debug else "release"
    for apk in sorted((APP / "app" / "build" / "outputs" / "apk" / kind).glob("*.apk")):
        print(f"android_apk: {apk} ({apk.stat().st_size / 1e6:.1f} MB)")


if __name__ == "__main__":
    main()
