plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

android {
    namespace = "academy.rawkode.dern"
    compileSdk = 35

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        applicationId = "academy.rawkode.dern"
        minSdk = 28
        targetSdk = 35
        versionCode = flutter.versionCode
        versionName = flutter.versionName

        val abiProp = providers.gradleProperty("dern.abis").orNull
            ?: System.getenv("DERN_ANDROID_ABIS")
        if (!abiProp.isNullOrBlank()) {
            ndk {
                abiFilters.addAll(
                    abiProp.split(',', ' ').map { it.trim() }.filter { it.isNotEmpty() },
                )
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
        }
    }

    buildTypes {
        release {
            signingConfig = signingConfigs.getByName("debug")
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.16.0")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.9.1")
    implementation("androidx.autofill:autofill:1.3.0")
    implementation("androidx.credentials:credentials:1.5.0")
    implementation("androidx.biometric:biometric:1.1.0")
    implementation("androidx.browser:browser:1.8.0")
    implementation("androidx.fragment:fragment-ktx:1.8.5")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    implementation("net.java.dev.jna:jna:5.17.0@aar")
}

flutter {
    source = "../.."
}
