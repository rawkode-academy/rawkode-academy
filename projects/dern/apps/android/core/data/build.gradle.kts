// The typed repository over DernClient that the native app's screens call:
// every call runs off the main thread, maps errors to user-safe failures,
// runs its post-operation hooks and drops a secret result that completes
// after a lock (the lock-epoch guard). The platform services it needs are
// interfaces here, implemented by :app's adapters.
plugins {
    id("com.android.library")
}

android {
    namespace = "academy.rawkode.dern.data"
    compileSdk = libs.versions.android.compileSdk.get().toInt()

    defaultConfig {
        minSdk = libs.versions.android.minSdk.get().toInt()
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    testOptions {
        unitTests {
            // android.util.Log in the repository's hook runner returns
            // instead of throwing in the plain JVM tests.
            isReturnDefaultValues = true
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

// The real-core tests load the host build of dern-mobile through JNA. Every
// scripts/android.sh run leaves it in the Cargo target directory, next to
// the bindings it generated, so the two always come from the same sources,
// with the enrolled_keyring example the session tests unlock offline.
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
    // Recovery shares the Flutter app split in Dart, committed once before
    // Flutter is deleted (design-core WP-C7): the real-core test combines
    // them through the repository.
    systemProperty(
        "dern.flutterShamirFixture",
        rootDir.resolve("../../crates/dern-core/tests/fixtures/flutter-shamir.json").canonicalPath,
    )
}

dependencies {
    // The generated UniFFI records (ItemDetail, VaultSummary, ...) pass
    // through the repository to the screens, so the bindings are api.
    api(project(":platform"))
    // Passphrases reach the protection helpers as wiped SecretInput buffers.
    api(project(":core:security"))
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.jna) {
        artifact {
            type = "aar"
        }
    }

    testImplementation(libs.junit)
    testImplementation(libs.robolectric)
    // The desktop JNA jar carries libjnidispatch for Linux and macOS, which
    // the real-core tests need to load the host dern-mobile library.
    testImplementation(libs.jna)
}
