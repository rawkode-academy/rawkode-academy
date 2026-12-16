plugins {
    id("com.android.application") version "9.3.1"
    id("org.jetbrains.kotlin.plugin.compose") version "2.4.20"
}

val abi = providers.gradleProperty("sough.abi").getOrElse("arm64-v8a")
// The Play build: the real application id, both ARM ABIs and the upload key from the environment.
// Everything else is the side-by-side debug preview.
val release = providers.gradleProperty("sough.release").orNull == "true"
val engine = layout.buildDirectory.dir("engine")

android {
    namespace = "academy.rawkode.sough"
    compileSdk = 36
    defaultConfig {
        applicationId = if (release) "academy.rawkode.sough" else "academy.rawkode.sough.compose"
        manifestPlaceholders["appLabel"] = if (release) "Sough" else "Sough Preview"
        val notebook = providers.gradleProperty("sough.notebookProject").orNull.orEmpty()
        require(notebook.matches(Regex("[a-zA-Z0-9-]*")))
        buildConfigField("String", "NOTEBOOK_PROJECT", "\"$notebook\"")
        ndk.abiFilters.add(abi)
        if (release) ndk.abiFilters.add("armeabi-v7a")
        minSdk = 28
        targetSdk = 36
        // Play rejects a code it has seen, so a release requires the next one explicitly.
        versionCode = if (release) {
            providers.gradleProperty("sough.versionCode").get().toInt().also { require(it in 125..2100000000) }
        } else 1
        versionName = "0.1"
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    testOptions.unitTests.isIncludeAndroidResources = true
    // Robolectric downloads its android-all jars at test time, outside Gradle's
    // repositories; fetch them from Google's Maven Central mirror too.
    testOptions.unitTests.all {
        it.systemProperty("robolectric.dependency.repo.id", "google-maven-central")
        it.systemProperty("robolectric.dependency.repo.url", "https://maven-central.storage-download.googleapis.com/maven2")
    }
    signingConfigs {
        create("upload") {
            val path = System.getenv("SOUGH_KEYSTORE_PATH")?.takeIf { it.isNotBlank() }
            if (path != null) {
                storeFile = file(path)
                storePassword = requireNotNull(System.getenv("SOUGH_KEYSTORE_PASSWORD")) { "SOUGH_KEYSTORE_PASSWORD is required" }
                keyAlias = requireNotNull(System.getenv("SOUGH_KEY_ALIAS")) { "SOUGH_KEY_ALIAS is required" }
                keyPassword = requireNotNull(System.getenv("SOUGH_KEY_PASSWORD")) { "SOUGH_KEY_PASSWORD is required" }
            }
        }
    }
    buildTypes {
        release {
            val signed = System.getenv("SOUGH_KEYSTORE_PATH")?.isNotBlank() == true
            require(signed || System.getenv("SOUGH_REQUIRE_RELEASE_SIGNING") != "true") {
                "SOUGH_REQUIRE_RELEASE_SIGNING=true but SOUGH_KEYSTORE_PATH is not set."
            }
            if (signed) signingConfig = signingConfigs.getByName("upload")
            isMinifyEnabled = false
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    sourceSets.getByName("main") {
        jniLibs.directories.add("build/engine/jniLibs")
        kotlin.directories.add("build/engine/bindings")
    }
}

androidComponents {
    beforeVariants { it.enable = if (release) it.buildType == "release" else it.buildType == "debug" }
}

kotlin {
    compilerOptions { jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17 }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2025.10.01"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-core:1.7.8")
    implementation("androidx.activity:activity-compose:1.11.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.9.4")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.9.4")
    implementation("androidx.media3:media3-exoplayer:1.11.1")
    implementation("androidx.media3:media3-session:1.11.1")
    implementation("com.google.mlkit:genai-prompt:1.0.0")
    implementation("com.google.android.gms:play-services-auth:21.5.1")
    implementation("androidx.browser:browser:1.8.0")
    implementation("io.coil-kt.coil3:coil-compose:3.3.0")
    implementation("io.coil-kt.coil3:coil-network-okhttp:3.3.0")
    implementation("com.google.crypto.tink:tink-android:1.24.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-guava:1.10.2")
    implementation("net.java.dev.jna:jna:5.17.0@aar")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.robolectric:robolectric:4.16")
    testImplementation(platform("androidx.compose:compose-bom:2025.10.01"))
    testImplementation("androidx.compose.ui:ui-test-junit4")
    debugImplementation(platform("androidx.compose:compose-bom:2025.10.01"))
    debugImplementation("androidx.compose.ui:ui-test-manifest")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.10.2")
}

val buildEngine by tasks.registering(Exec::class) {
    inputs.property("abi", abi)
    inputs.property("release", release)
    inputs.files("../../Cargo.toml", "../../Cargo.lock", "../../scripts/android-engine.sh")
    inputs.dir("../../crates")
    outputs.dir(engine)
    commandLine("bash", "../../scripts/android-engine.sh", abi, if (release) "release" else "debug")
}
tasks.named("preBuild") { dependsOn(buildEngine) }
