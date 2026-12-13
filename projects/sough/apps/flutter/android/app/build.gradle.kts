plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

android {
    namespace = "academy.rawkode.sough"
    compileSdk = 36

    val selectedAbis: Set<String> = run {
        val explicit = providers.gradleProperty("sough.abis").orNull
            ?: System.getenv("SOUGH_ANDROID_ABIS")
        if (!explicit.isNullOrBlank()) {
            explicit.split(',', ' ').map { it.trim() }.filter { it.isNotEmpty() }.toSet()
        } else {
            val targetPlatforms = providers.gradleProperty("target-platform").orNull.orEmpty()
            targetPlatforms.split(',').mapNotNull {
                when (it.trim()) {
                    "android-arm64" -> "arm64-v8a"
                    "android-arm" -> "armeabi-v7a"
                    "android-x64" -> "x86_64"
                    "android-x86" -> "x86"
                    else -> null
                }
            }.toSet()
        }
    }

    val releaseStorePath = System.getenv("SOUGH_KEYSTORE_PATH")?.takeIf { it.isNotBlank() }
    val requireReleaseSigning = System.getenv("SOUGH_REQUIRE_RELEASE_SIGNING")
        ?.equals("true", ignoreCase = true) == true
    if (requireReleaseSigning && releaseStorePath == null) {
        throw org.gradle.api.GradleException("SOUGH_REQUIRE_RELEASE_SIGNING=true but SOUGH_KEYSTORE_PATH is not set.")
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        applicationId = "academy.rawkode.sough"
        minSdk = 28
        targetSdk = 36
        versionCode = flutter.versionCode
        versionName = flutter.versionName

        if (selectedAbis.isNotEmpty()) {
            ndk {
                abiFilters.addAll(selectedAbis)
            }
        }
    }

    sourceSets {
        getByName("main") {
            val uniffiDir = file("build/generated/uniffi")
            if (uniffiDir.exists() && uniffiDir.walkTopDown().any { it.isFile && it.extension == "kt" }) {
                java.srcDir(uniffiDir)
                java.srcDir("src/uniffi/kotlin")
            } else {
                java.srcDir("src/stub/kotlin")
            }
        }
    }

    packaging {
        jniLibs {
            useLegacyPackaging = false
            if (selectedAbis.isNotEmpty()) {
                val allKnownAbis = listOf("arm64-v8a", "armeabi-v7a", "x86", "x86_64", "riscv64")
                for (abi in allKnownAbis) {
                    if (abi !in selectedAbis) {
                        excludes += "lib/$abi/**"
                    }
                }
            }
        }
    }

    signingConfigs {
        if (releaseStorePath != null) {
            create("release") {
                storeFile = file(releaseStorePath)
                storePassword = System.getenv("SOUGH_KEYSTORE_PASSWORD")
                    ?: throw org.gradle.api.GradleException("SOUGH_KEYSTORE_PASSWORD is required when SOUGH_KEYSTORE_PATH is set.")
                keyAlias = System.getenv("SOUGH_KEY_ALIAS")
                    ?: throw org.gradle.api.GradleException("SOUGH_KEY_ALIAS is required when SOUGH_KEYSTORE_PATH is set.")
                keyPassword = System.getenv("SOUGH_KEY_PASSWORD")
                    ?: throw org.gradle.api.GradleException("SOUGH_KEY_PASSWORD is required when SOUGH_KEYSTORE_PATH is set.")
            }
        }
    }

    buildTypes {
        release {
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
    testImplementation("junit:junit:4.13.2")
    implementation("com.google.mlkit:genai-prompt:1.0.0")
    implementation("com.google.android.gms:play-services-auth:21.5.1")
    implementation("com.google.crypto.tink:tink-android:1.24.0")
    implementation("androidx.core:core-ktx:1.16.0")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.9.1")
    implementation("androidx.browser:browser:1.8.0")
    implementation("androidx.fragment:fragment-ktx:1.8.5")
    implementation("androidx.media3:media3-exoplayer:1.11.1")
    implementation("androidx.media3:media3-session:1.11.1")
    implementation("androidx.media3:media3-common:1.11.1")
    implementation("androidx.media3:media3-datasource:1.11.1")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-guava:1.10.2")
    implementation("net.java.dev.jna:jna:5.17.0@aar")
}

flutter {
    source = "../.."
}
