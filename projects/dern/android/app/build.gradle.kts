plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.android)
    alias(libs.plugins.kotlin.compose)
}

android {
    namespace = "academy.rawkode.dern"
    compileSdk = 35

    val abiFiltersProp = (findProperty("abiFilters") as String?)
        ?.split(',')
        ?.map { it.trim() }
        ?.filter { it.isNotEmpty() }
        ?: System.getenv("DERN_ANDROID_ABIS")
            ?.split(',', ' ')
            ?.map { it.trim() }
            ?.filter { it.isNotEmpty() }
        ?: listOf("arm64-v8a")

    val releaseStorePath = System.getenv("DERN_KEYSTORE_PATH")?.takeIf { it.isNotBlank() }

    defaultConfig {
        applicationId = "academy.rawkode.dern"
        minSdk = 28
        targetSdk = 35
        versionCode = 1
        versionName = "0.1.0"
        ndk { abiFilters += abiFiltersProp }
    }

    signingConfigs {
        create("release") {
            if (releaseStorePath != null) {
                storeFile = file(releaseStorePath)
                storePassword = System.getenv("DERN_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("DERN_KEY_ALIAS")
                keyPassword = System.getenv("DERN_KEY_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            if (releaseStorePath != null) {
                signingConfig = signingConfigs.getByName("release")
            }
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
    }

    // scripts/android.sh writes the Rust library to src/main/jniLibs and the
    // UniFFI Kotlin bindings here.
    sourceSets["main"].java.srcDir("build/generated/uniffi")

    packaging {
        jniLibs { useLegacyPackaging = false }
    }
    testOptions {
        unitTests.isReturnDefaultValues = true
    }
}

kotlin {
    jvmToolchain(17)
}

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.lifecycle.process)
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.material3)
    implementation(libs.compose.material.icons)
    implementation(libs.compose.ui.tooling.preview)
    implementation(libs.kotlinx.coroutines.android)
    // Unlocking with a fingerprint or the screen lock.
    implementation(libs.androidx.biometric)
    implementation(libs.androidx.fragment)
    // Suggestions shown in the keyboard (Android 11 and later).
    implementation(libs.androidx.autofill)
    // Android 14+ Credential Manager passkeys & passwords provider.
    implementation(libs.androidx.credentials)
    // Pairing & TOTP QR codes: drawing them, and scanning with the camera.
    implementation(libs.zxing.core)
    implementation(libs.zxing.embedded)
    // UniFFI's bindings call the Rust library through JNA.
    implementation("net.java.dev.jna:jna:${libs.versions.jna.get()}@aar")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20240303")
}
