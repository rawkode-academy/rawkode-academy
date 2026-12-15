// The native Android app. It keeps the Flutter app's identity (package,
// signer lineage, filesDir/dern) so it installs over it, and wires
// :core:data's repository to :platform through the adapters in
// academy.rawkode.dern.adapters. MainActivity hosts the Compose root: the
// root state, the session holder and the privacy shield.
plugins {
    id("com.android.application")
    alias(libs.plugins.kotlin.compose)
}

// Release identity, from Gradle properties first and the environment second
// (scripts/publish-play.sh passes both). Play refuses a versionCode it has
// seen, so a release without a build number fails rather than shipping 1.
fun dernSetting(property: String, environment: String): String? =
    providers.gradleProperty(property).orNull?.takeIf { it.isNotBlank() }
        ?: System.getenv(environment)?.takeIf { it.isNotBlank() }

fun dernNumber(property: String, environment: String): Int? =
    dernSetting(property, environment)?.let { value ->
        value.toIntOrNull()?.takeIf { it > 0 }
            ?: throw GradleException("$property / $environment must be a positive whole number, not \"$value\".")
    }

val dernBuildNumber: Int? = dernNumber("dern.buildNumber", "DERN_BUILD_NUMBER")
val dernBuildName: String = dernSetting("dern.buildName", "DERN_BUILD_NAME") ?: "0.0.0-dev"
// The highest versionCode Play has seen (the DERN_VERSION_CODE_FLOOR
// repository variable). An offline second check beside publish-play.mjs's
// query of Play itself.
val dernVersionCodeFloor: Int? = dernNumber("dern.versionCodeFloor", "DERN_VERSION_CODE_FLOOR")

// Only these ABIs are packaged, so a dependency's native library (JNA's
// libjnidispatch.so for x86 and x86_64) cannot add an ABI that has no
// libdern_mobile.so. From dern.abis or DERN_ANDROID_ABIS, else the ABIs
// scripts/android.sh built into :platform's jniLibs.
val dernJniLibs: File = rootProject.file("platform/src/main/jniLibs")
val dernAbis: Set<String> =
    dernSetting("dern.abis", "DERN_ANDROID_ABIS")
        ?.split(',', ' ')?.map { it.trim() }?.filter { it.isNotEmpty() }?.toSet()
        ?: dernJniLibs.listFiles()
            ?.filter { File(it, "libdern_mobile.so").isFile }
            ?.map { it.name }?.toSet()
        ?: emptySet()

// Signing keeps the Flutter app's environment contract. A release that must
// be upload-signed (DERN_REQUIRE_RELEASE_SIGNING=true) fails at configuration
// time without a keystore, and a CI build without one leaves the bundle
// unsigned rather than debug-signed. Local release builds fall back to the
// debug key.
val dernKeystorePath: String? = System.getenv("DERN_KEYSTORE_PATH")?.takeIf { it.isNotBlank() }
val dernRequireReleaseSigning: Boolean =
    System.getenv("DERN_REQUIRE_RELEASE_SIGNING").equals("true", ignoreCase = true)
val dernOnCi: Boolean = System.getenv("CI").equals("true", ignoreCase = true)
if (dernRequireReleaseSigning && dernKeystorePath == null) {
    throw GradleException("DERN_REQUIRE_RELEASE_SIGNING=true but DERN_KEYSTORE_PATH is not set.")
}

android {
    namespace = "academy.rawkode.dern"
    compileSdk = libs.versions.android.compileSdk.get().toInt()

    defaultConfig {
        applicationId = "academy.rawkode.dern"
        minSdk = libs.versions.android.minSdk.get().toInt()
        targetSdk = libs.versions.android.compileSdk.get().toInt()
        versionCode = dernBuildNumber ?: 1
        versionName = dernBuildName
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"

        if (dernAbis.isNotEmpty()) {
            ndk {
                abiFilters.addAll(dernAbis)
            }
        }
    }

    signingConfigs {
        if (dernKeystorePath != null) {
            create("release") {
                storeFile = file(dernKeystorePath)
                storePassword = System.getenv("DERN_KEYSTORE_PASSWORD")
                    ?: throw GradleException("DERN_KEYSTORE_PASSWORD is required when DERN_KEYSTORE_PATH is set.")
                keyAlias = System.getenv("DERN_KEY_ALIAS")
                    ?: throw GradleException("DERN_KEY_ALIAS is required when DERN_KEYSTORE_PATH is set.")
                keyPassword = System.getenv("DERN_KEY_PASSWORD")
                    ?: throw GradleException("DERN_KEY_PASSWORD is required when DERN_KEYSTORE_PATH is set.")
            }
        }
    }

    buildTypes {
        release {
            // Set explicitly: R8 shrinks and obfuscates the release, as the
            // Flutter build did. :platform's consumer rules keep JNA and the
            // UniFFI bindings, which are resolved by name.
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
            signingConfig = when {
                dernKeystorePath != null -> signingConfigs.getByName("release")
                dernOnCi -> null
                else -> signingConfigs.getByName("debug")
            }
        }
    }

    packaging {
        jniLibs {
            // Uncompressed and page-aligned, so the libraries load from the
            // APK on 16 KB-page devices (checked by android-verify-bundle.sh).
            useLegacyPackaging = false
        }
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

// A release needs a build number above the floor, the real UniFFI bindings
// and libdern_mobile.so for every packaged ABI. Checked when a release is
// built, not when the project is configured, so debug builds, tests and lint
// need none of it.
val verifyDernRelease by tasks.registering {
    description = "Checks the release versionCode, the UniFFI bindings and libdern_mobile.so for every packaged ABI"
    val buildNumber = dernBuildNumber
    val floor = dernVersionCodeFloor
    val abis = dernAbis
    val jniLibs = dernJniLibs
    val bindings = rootProject.file("platform/build/generated/uniffi")
    doLast {
        if (buildNumber == null) {
            throw GradleException("A release needs a versionCode: pass -Pdern.buildNumber=<n> or set DERN_BUILD_NUMBER.")
        }
        if (floor != null && buildNumber <= floor) {
            throw GradleException("versionCode $buildNumber is not above DERN_VERSION_CODE_FLOOR $floor: Play refuses it.")
        }
        if (!bindings.walkTopDown().any { it.isFile && it.extension == "kt" }) {
            throw GradleException("No UniFFI bindings under $bindings: run scripts/android.sh --release first.")
        }
        if (abis.isEmpty()) {
            throw GradleException("No ABI to package: run scripts/android.sh --release --abis <abis> first.")
        }
        val missing = abis.filterNot { File(jniLibs, "$it/libdern_mobile.so").isFile }
        if (missing.isNotEmpty()) {
            throw GradleException("libdern_mobile.so is missing for ${missing.joinToString()}: run scripts/android.sh --release --abis ${abis.joinToString(",")}.")
        }
    }
}

tasks.matching { it.name == "preReleaseBuild" }.configureEach {
    dependsOn(verifyDernRelease)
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
