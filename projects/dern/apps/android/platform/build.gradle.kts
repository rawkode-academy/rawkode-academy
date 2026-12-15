// The reusable Android platform code: autofill, the credential provider, the
// Keystore, the clipboard, auto-lock, the OAuth keep-alive and recovery.
// Both the Flutter Android app and the native app depend on this module.
//
// Plugin versions come from the including build (apps/android or
// apps/flutter/android), so they are not repeated here.
plugins {
    id("com.android.library")
}

android {
    namespace = "academy.rawkode.dern.platform"
    compileSdk = libs.versions.android.compileSdk.get().toInt()

    defaultConfig {
        minSdk = libs.versions.android.minSdk.get().toInt()
        // JNA and the UniFFI bindings are resolved by name: every app that
        // shrinks its code keeps them.
        consumerProguardFiles("proguard-rules.pro")
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    testOptions {
        unitTests {
            // Robolectric reads the merged manifest (the sheet activities)
            // and the module's themes.
            isIncludeAndroidResources = true
        }
    }

    sourceSets {
        getByName("main") {
            // scripts/android.sh generates the UniFFI bindings here. Without
            // them the stub sources compile instead, and every native call
            // reports that dern-mobile is unavailable.
            val uniffiDir = file("build/generated/uniffi")
            if (uniffiDir.exists() && uniffiDir.walkTopDown().any { it.isFile && it.extension == "kt" }) {
                kotlin.directories.add(uniffiDir.path)
                kotlin.directories.add("src/uniffi/kotlin")
            } else {
                kotlin.directories.add("src/stub/kotlin")
            }
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

dependencies {
    testImplementation(libs.junit)
    testImplementation(libs.org.json)
    testImplementation(libs.robolectric)
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.lifecycle.runtime.ktx)
    implementation(libs.androidx.autofill)
    implementation(libs.androidx.credentials)
    implementation(libs.androidx.credentials.play.services.auth)
    implementation(libs.androidx.biometric)
    implementation(libs.androidx.browser)
    implementation(libs.androidx.fragment.ktx)
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.jna) {
        artifact {
            type = "aar"
        }
    }
}
