plugins {
    id("com.android.application") version "9.3.1"
    id("org.jetbrains.kotlin.plugin.compose") version "2.4.20"
}

val shared = file("../flutter/android/app/src")
val abi = providers.gradleProperty("sough.abi").getOrElse("arm64-v8a")
val migration = providers.gradleProperty("sough.migration").orNull == "true"
// Produce an unsigned candidate only when explicitly requested. Never read Play credentials.
val candidate = providers.gradleProperty("sough.candidate").orNull == "true"
require(!candidate || !migration)
val engine = layout.buildDirectory.dir("engine")
val sharedAndroid by tasks.registering(Sync::class) {
    from(shared.resolve("main/kotlin"), shared.resolve("uniffi/kotlin"))
    include("**/OAuthKeepAliveService.kt", "**/Nano.kt", "**/AutoBrowse.kt", "**/AutoCatalogModels.kt", "**/BriefingStorage.kt",
        "**/FeedRefresh*.kt", "**/SoughApplication.kt", "**/SoughMediaLibraryService.kt",
        "**/SoughNativeRuntime*.kt")
    into(layout.buildDirectory.dir("sharedAndroid"))
}

android {
    namespace = "academy.rawkode.sough"
    compileSdk = 36
    defaultConfig {
        applicationId = when {
            candidate -> "academy.rawkode.sough"
            migration -> "academy.rawkode.sough.migration"
            else -> "academy.rawkode.sough.compose"
        }
        manifestPlaceholders["appLabel"] = if (candidate) "Sough" else "Sough Preview"
        val notebook = providers.gradleProperty("sough.notebookProject").orNull.orEmpty()
        require(notebook.matches(Regex("[a-zA-Z0-9-]*")))
        buildConfigField("String", "NOTEBOOK_PROJECT", "\"$notebook\"")
        buildConfigField("boolean", "MIGRATION_TEST", migration.toString())
        ndk.abiFilters.add(abi)
        if (candidate) ndk.abiFilters.add("armeabi-v7a")
        minSdk = 28
        targetSdk = 36
        versionCode = when {
            candidate -> {
                val previous = providers.gradleProperty("sough.previousVersion").get().toInt()
                providers.gradleProperty("sough.versionCode").get().toInt().also {
                    require(previous > 0 && it > previous && it <= 2100000000)
                }
            }
            migration -> 102
            else -> 1
        }
        versionName = "0.1"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    testOptions.unitTests.isIncludeAndroidResources = true
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    sourceSets.getByName("main") {
        res.directories.add("../flutter/android/app/src/main/res")
        jniLibs.directories.add("build/engine/jniLibs")
        kotlin.directories.addAll(listOf("build/engine/bindings", "build/sharedAndroid"))
    }
}

androidComponents {
    beforeVariants { it.enable = if (candidate) it.buildType == "release" else it.buildType == "debug" }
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
    implementation("com.google.crypto.tink:tink-android:1.24.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-guava:1.10.2")
    implementation("net.java.dev.jna:jna:5.17.0@aar")
    androidTestImplementation(platform("androidx.compose:compose-bom:2025.10.01"))
    androidTestImplementation("androidx.compose.ui:ui-test-junit4")
    androidTestImplementation("androidx.test:runner:1.6.2")
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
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
    inputs.property("candidate", candidate)
    inputs.files("../../Cargo.toml", "../../Cargo.lock", "../../scripts/android-engine.sh")
    inputs.dir("../../crates")
    outputs.dir(engine)
    commandLine("bash", "../../scripts/android-engine.sh", abi, if (candidate) "release" else "debug")
}
tasks.named("preBuild") { dependsOn(buildEngine, sharedAndroid) }
