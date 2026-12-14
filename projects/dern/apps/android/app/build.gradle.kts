// The native Android app. It keeps the Flutter app's identity (package,
// signer lineage, filesDir/dern) so it installs over it, and wires
// :core:data's repository to :platform through the adapters in
// academy.rawkode.dern.adapters. MainActivity arrives with the root UI.
plugins {
    id("com.android.application")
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
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

dependencies {
    implementation(project(":platform"))
    implementation(project(":core:data"))
    implementation(libs.androidx.fragment.ktx)
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.jna) {
        artifact {
            type = "aar"
        }
    }

    testImplementation(libs.junit)
}
