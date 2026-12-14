plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

android {
    namespace = "academy.rawkode.dern"
    compileSdk = 36

    val selectedAbis: Set<String> = run {
        val explicit = providers.gradleProperty("dern.abis").orNull
            ?: System.getenv("DERN_ANDROID_ABIS")
        if (!explicit.isNullOrBlank()) {
            explicit.split(',', ' ').map { it.trim() }.filter { it.isNotEmpty() }.toSet()
        } else {
            val targetPlatforms = providers.gradleProperty("target-platform").orNull.orEmpty()
            targetPlatforms.split(',').mapNotNull {
                when (it.trim()) {
                    "android-arm64" -> "arm64-v8a"
                    "android-arm" -> "armeabi-v7a"
                    "android-x64" -> "x86_64"
                    else -> null
                }
            }.toSet()
        }
    }

    val releaseStorePath = System.getenv("DERN_KEYSTORE_PATH")?.takeIf { it.isNotBlank() }
    val requireReleaseSigning = System.getenv("DERN_REQUIRE_RELEASE_SIGNING")
        ?.equals("true", ignoreCase = true) == true
    if (requireReleaseSigning && releaseStorePath == null) {
        throw org.gradle.api.GradleException("DERN_REQUIRE_RELEASE_SIGNING=true but DERN_KEYSTORE_PATH is not set.")
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        applicationId = "academy.rawkode.dern"
        minSdk = 28
        targetSdk = 36
        versionCode = flutter.versionCode
        versionName = flutter.versionName

        // Only the ABIs the Rust and Go libraries were built for, so a
        // dependency's native library (JNA's) cannot add an ABI that has no
        // libflutter.
        if (selectedAbis.isNotEmpty()) {
            ndk {
                abiFilters.addAll(selectedAbis)
            }
        }
    }

    sourceSets {
        getByName("main") {
            // :platform compiles the UniFFI bindings that scripts/android.sh
            // generates; the dispatcher follows the same choice, so both
            // modules are either bound or stubbed.
            val uniffiDir = file("../../../android/platform/build/generated/uniffi")
            if (uniffiDir.exists() && uniffiDir.walkTopDown().any { it.isFile && it.extension == "kt" }) {
                kotlin.directories.add("src/uniffi/kotlin")
            } else {
                kotlin.directories.add("src/stub/kotlin")
            }
        }
    }

    packaging {
        jniLibs {
            useLegacyPackaging = false
            if (selectedAbis.isNotEmpty()) {
                val allAbis = setOf("arm64-v8a", "armeabi-v7a", "x86", "x86_64")
                excludes += (allAbis - selectedAbis).map { "lib/$it/**" }
            }
        }
    }

    signingConfigs {
        if (releaseStorePath != null) {
            create("release") {
                storeFile = file(releaseStorePath)
                storePassword = System.getenv("DERN_KEYSTORE_PASSWORD")
                    ?: throw org.gradle.api.GradleException("DERN_KEYSTORE_PASSWORD is required when DERN_KEYSTORE_PATH is set.")
                keyAlias = System.getenv("DERN_KEY_ALIAS")
                    ?: throw org.gradle.api.GradleException("DERN_KEY_ALIAS is required when DERN_KEYSTORE_PATH is set.")
                keyPassword = System.getenv("DERN_KEY_PASSWORD")
                    ?: throw org.gradle.api.GradleException("DERN_KEY_PASSWORD is required when DERN_KEYSTORE_PATH is set.")
            }
        }
    }

    testOptions {
        unitTests {
            // Robolectric reads the merged manifest (DernApplication and the
            // sheet activities) and the app's themes.
            isIncludeAndroidResources = true
        }
    }

    buildTypes {
        release {
            // Debug-signed unless a release keystore is given, so local release
            // builds work without one; Play uploads set DERN_REQUIRE_RELEASE_SIGNING.
            signingConfig = if (releaseStorePath != null) {
                signingConfigs.getByName("release")
            } else {
                signingConfigs.getByName("debug")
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
    implementation(project(":platform"))
    implementation("androidx.core:core-ktx:1.16.0")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.9.1")
    implementation("androidx.autofill:autofill:1.3.0")
    implementation("androidx.credentials:credentials:1.5.0")
    implementation("androidx.credentials:credentials-play-services-auth:1.5.0")
    implementation("androidx.biometric:biometric:1.1.0")
    implementation("androidx.browser:browser:1.8.0")
    implementation("androidx.fragment:fragment-ktx:1.8.5")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    implementation("net.java.dev.jna:jna:5.17.0@aar")
}

flutter {
    source = "../.."
}
