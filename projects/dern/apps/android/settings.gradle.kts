// Dern's native Android build: plain Gradle, no Flutter plugin loader.
//
// :platform holds the reusable, security-critical Kotlin (autofill, the
// credential provider, the Keystore, the clipboard, auto-lock, the OAuth
// keep-alive and recovery). The Flutter Android app (apps/flutter/android)
// includes this same module, so there is one copy of that code.
pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "dern-android"

include(":platform")
