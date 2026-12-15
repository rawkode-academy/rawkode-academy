// Dern's native Android build: plain Gradle, no Flutter plugin loader.
//
// :platform holds the reusable, security-critical Kotlin (autofill, the
// credential provider, the Keystore, the clipboard, auto-lock, the OAuth
// keep-alive and recovery). The Flutter Android app (apps/flutter/android)
// includes this same module, so there is one copy of that code.
//
// :core:data is the typed repository over DernClient that the native app's
// screens call, and :app is the native app, which wires the repository to
// :platform through small adapters. Both need the UniFFI bindings
// (scripts/android.sh), so the Flutter build includes neither.
//
// :core:security is plain Kotlin with no Android dependency (secret input
// buffers). :core:ui is the Compose design system and its secure primitives.
// :lint-rules holds the custom Lint checks every Android module runs.
//
// :feature:* are the screens. A feature depends only on :core:data,
// :core:ui and :core:security, never on :app or another feature; :app
// wires each one into the root.
pluginManagement {
    repositories {
        google()
        // Google's mirror of Maven Central ahead of it: repo.maven.apache.org rate
        // limits CI runners (HTTP 429). Maven Central stays as the fallback.
        maven("https://maven-central.storage-download.googleapis.com/maven2/")
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        maven("https://maven-central.storage-download.googleapis.com/maven2/")
        mavenCentral()
    }
}

rootProject.name = "dern-android"

include(":platform")
include(":core:security")
include(":core:ui")
include(":core:data")
include(":feature:onboarding")
include(":feature:lock")
include(":feature:vaults")
include(":feature:watchtower")
include(":feature:generator")
include(":feature:settings")
include(":feature:passkeys")
include(":feature:transfer")
include(":feature:devices")
include(":feature:recovery")
include(":feature:purge")
include(":app")
include(":lint-rules")
