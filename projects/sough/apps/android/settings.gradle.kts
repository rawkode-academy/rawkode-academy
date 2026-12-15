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
    repositories {
        google()
        maven("https://maven-central.storage-download.googleapis.com/maven2/")
        mavenCentral()
    }
}
rootProject.name = "sough-native"
