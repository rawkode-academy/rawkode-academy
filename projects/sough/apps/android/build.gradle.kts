plugins {
    id("com.android.application") version "9.3.1"
    id("org.jetbrains.kotlin.plugin.compose") version "2.4.20"
}

val shared = file("../flutter/android/app/src")
val abi = providers.gradleProperty("sough.abi").getOrElse("arm64-v8a")
val engine = layout.buildDirectory.dir("engine")
val sharedAndroid by tasks.registering(Sync::class) {
    from(shared.resolve("main/kotlin"), shared.resolve("uniffi/kotlin"))
    include("**/AutoBrowse.kt", "**/AutoCatalogModels.kt", "**/BriefingStorage.kt",
        "**/FeedRefresh*.kt", "**/SoughApplication.kt", "**/SoughMediaLibraryService.kt",
        "**/SoughNativeRuntime*.kt")
    into(layout.buildDirectory.dir("sharedAndroid"))
}

android {
    namespace = "academy.rawkode.sough"
    compileSdk = 36
    defaultConfig {
        applicationId = "academy.rawkode.sough.compose"
        ndk.abiFilters.add(abi)
        minSdk = 28
        targetSdk = 36
        versionCode = 1
        versionName = "0.1"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }
    buildFeatures { compose = true }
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
    beforeVariants(selector().withBuildType("release")) { it.enable = false }
}

kotlin {
    compilerOptions { jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17 }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2025.10.01"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.11.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.9.4")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.9.4")
    implementation("androidx.media3:media3-exoplayer:1.11.1")
    implementation("androidx.media3:media3-session:1.11.1")
    implementation("com.google.crypto.tink:tink-android:1.24.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-guava:1.10.2")
    implementation("net.java.dev.jna:jna:5.17.0@aar")
    androidTestImplementation(platform("androidx.compose:compose-bom:2025.10.01"))
    androidTestImplementation("androidx.compose.ui:ui-test-junit4")
    androidTestImplementation("androidx.test:runner:1.6.2")
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.10.2")
}

val buildEngine by tasks.registering(Exec::class) {
    inputs.property("abi", abi)
    inputs.files("../../Cargo.toml", "../../Cargo.lock", "../../scripts/android-engine.sh")
    inputs.dir("../../crates")
    outputs.dir(engine)
    commandLine("bash", "../../scripts/android-engine.sh", abi)
}
tasks.named("preBuild") { dependsOn(buildEngine, sharedAndroid) }
