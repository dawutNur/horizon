// The APK: no Java or Kotlin of its own. Android's NativeActivity loads libhorizon_android.so, which
// tools/android_apk.py (or the android workflow) builds with cargo-ndk into src/main/jniLibs.
plugins {
    id("com.android.application")
}

android {
    namespace = "dev.horizon.game"
    compileSdk = 35
    ndkVersion = providers.environmentVariable("ANDROID_NDK_VERSION").getOrElse("27.2.12479018")

    defaultConfig {
        applicationId = "dev.horizon.game"
        // 26: AAudio (cpal's sound output) and Vulkan 1.0 everywhere wgpu needs it.
        minSdk = 26
        targetSdk = 35
        versionCode = 1
        versionName = providers.environmentVariable("HORIZON_VERSION").getOrElse("0.1.0-dev")
        ndk {
            abiFilters += listOf("arm64-v8a")
        }
    }

    buildTypes {
        release {
            // R8: shrinks, optimizes and obfuscates any Java the app or a library brings, and
            // drops unused resources. The game itself is native: its size is the Rust library's,
            // built with the `android` profile (fat LTO, one codegen unit, symbols stripped).
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
            // Installable test builds: signed with the debug key unless a release key is given
            // (HORIZON_ANDROID_KEYSTORE and its passwords).
            signingConfig = signingConfigs.getByName(
                if (System.getenv("HORIZON_ANDROID_KEYSTORE") != null) "release" else "debug"
            )
        }
    }

    signingConfigs {
        create("release") {
            System.getenv("HORIZON_ANDROID_KEYSTORE")?.let { storeFile = file(it) }
            storePassword = System.getenv("HORIZON_ANDROID_KEYSTORE_PASSWORD")
            keyAlias = System.getenv("HORIZON_ANDROID_KEY_ALIAS")
            keyPassword = System.getenv("HORIZON_ANDROID_KEY_PASSWORD")
        }
    }

    packaging {
        jniLibs {
            // Compressed in the APK (a much smaller download); Android extracts it on install.
            useLegacyPackaging = true
            // Already stripped by Cargo; this keeps AGP from looking for the NDK's strip tool.
            keepDebugSymbols += "**/*.so"
        }
    }

    buildFeatures {
        buildConfig = false
    }
}
