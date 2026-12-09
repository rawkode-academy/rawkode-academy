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
                abiFilters.addAll(abiProp.split(",").map { it.trim() }.filter { it.isNotEmpty() })
            }
        }
    }

    sourceSets {
        getByName("main") {
            val uniffiDir = layout.buildDirectory.dir("generated/uniffi").get().asFile
            if (uniffiDir.exists()) {
                java.srcDir(uniffiDir)
            }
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
    implementation("androidx.biometric:biometric:1.1.0")
    implementation("androidx.fragment:fragment-ktx:1.8.5")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    implementation("net.java.dev.jna:jna:5.17.0@aar")
}

flutter {
    source = "../.."
}
