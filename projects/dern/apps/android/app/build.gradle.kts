// The native Android app. It keeps the Flutter app's identity (package,
// signer lineage, filesDir/dern) so it installs over it, and wires
// :core:data's repository to :platform through the adapters in
// academy.rawkode.dern.adapters. MainActivity hosts the Compose root: the
// root state, the session holder and the privacy shield.
plugins {
    id("com.android.application")
    alias(libs.plugins.kotlin.compose)
}

android {
    namespace = "academy.rawkode.dern"
    compileSdk = libs.versions.android.compileSdk.get().toInt()

    defaultConfig {
        applicationId = "academy.rawkode.dern"
        minSdk = libs.versions.android.minSdk.get().toInt()
        targetSdk = libs.versions.android.compileSdk.get().toInt()
        versionCode = 1
        versionName = "0.0.0-dev"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
    }

    testOptions {
        unitTests {
            // Robolectric launches MainActivity from the merged manifest
            // and needs its theme.
            isIncludeAndroidResources = true
        }
        // The device half of the conformance suite (src/androidTest): what
        // a JVM cannot show, on emulators Gradle boots from the SDK of
        // `nix develop .#android-emulator`. `androidDevicesGroupDebugAndroidTest`
        // runs both; the nightly androidDevices pipeline runs it.
        managedDevices {
            localDevices {
                create("pixelApi35") {
                    device = "Pixel 6"
                    apiLevel = 35
                    systemImageSource = "google"
                    testedAbi = "x86_64"
                }
                create("pixelApi35SixteenKilobytePages") {
                    device = "Pixel 6"
                    apiLevel = 35
                    systemImageSource = "google"
                    testedAbi = "x86_64"
                    pageAlignment = com.android.build.api.dsl.ManagedVirtualDevice.PageAlignment.FORCE_16KB_PAGES
                }
            }
            groups {
                create("androidDevices") {
                    targetDevices.add(localDevices["pixelApi35"])
                    targetDevices.add(localDevices["pixelApi35SixteenKilobytePages"])
                }
            }
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

// SecurityConformanceTest runs the app's own object graph over the real
// core: the host build of dern-mobile through JNA and the enrolled_keyring
// example, both of which scripts/android.sh leaves in the Cargo target
// directory (as for :core:data's real-core tests).
val dernTargetDirectory: File = providers.environmentVariable("CARGO_TARGET_DIR").orNull
    ?.let(::File)
    ?: rootDir.resolve("../../target")
val hostLibraryName = if (System.getProperty("os.name").startsWith("Mac")) {
    "libdern_mobile.dylib"
} else {
    "libdern_mobile.so"
}

tasks.withType<Test>().configureEach {
    // The generated bindings pick Android's SystemCleaner on API 34+, which
    // Robolectric backs with the JDK's internal cleaner factory.
    jvmArgs("--add-exports=java.base/jdk.internal.ref=ALL-UNNAMED")
    systemProperty(
        "uniffi.component.dern_mobile.libraryOverride",
        dernTargetDirectory.resolve("debug/$hostLibraryName").canonicalPath,
    )
    systemProperty(
        "dern.enrolledKeyring",
        dernTargetDirectory.resolve("debug/examples/enrolled_keyring").canonicalPath,
    )
}

dependencies {
    implementation(project(":platform"))
    implementation(project(":core:data"))
    implementation(project(":core:ui"))
    implementation(project(":feature:onboarding"))
    implementation(project(":feature:lock"))
    implementation(project(":feature:vaults"))
    implementation(project(":feature:watchtower"))
    implementation(project(":feature:generator"))
    implementation(project(":feature:settings"))
    implementation(project(":feature:passkeys"))
    implementation(project(":feature:transfer"))
    implementation(project(":feature:devices"))
    implementation(project(":feature:recovery"))
    implementation(project(":feature:purge"))
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.activity.compose)
    // The sign-in launcher's Custom Tabs.
    implementation(libs.androidx.browser)
    implementation(libs.androidx.compose.material.icons.core)
    implementation(libs.androidx.compose.material3.adaptive.navigation.suite)
    implementation(libs.androidx.fragment.ktx)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.navigation3.runtime)
    implementation(libs.androidx.navigation3.ui)
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.jna) {
        artifact {
            type = "aar"
        }
    }

    testImplementation(platform(libs.androidx.compose.bom))
    testImplementation(libs.androidx.compose.ui.test.junit4)
    testImplementation(libs.androidx.test.core)
    testImplementation(libs.androidx.test.ext.junit)
    testImplementation(libs.junit)
    testImplementation(libs.robolectric)
    // The desktop JNA jar carries libjnidispatch for Linux and macOS, which
    // the conformance suite needs to load the host dern-mobile library.
    testImplementation(libs.jna)
    debugImplementation(libs.androidx.compose.ui.test.manifest)

    androidTestImplementation(libs.androidx.test.core)
    androidTestImplementation(libs.androidx.test.ext.junit)
    androidTestImplementation(libs.androidx.test.runner)
    androidTestImplementation(libs.junit)
}
