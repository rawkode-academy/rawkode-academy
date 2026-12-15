plugins {
    alias(libs.plugins.android.application) apply false
    alias(libs.plugins.android.library) apply false
    alias(libs.plugins.android.lint) apply false
    alias(libs.plugins.kotlin.android) apply false
    alias(libs.plugins.kotlin.compose) apply false
    alias(libs.plugins.kotlin.jvm) apply false
}

// Every Android module of this build runs Dern's custom Lint checks
// (:lint-rules) in lintDebug, so a module added later cannot skip them. The
// Flutter Android build includes :platform without this file, so it never
// needs :lint-rules.
subprojects {
    val lintRules = ":lint-rules"
    if (path != lintRules) {
        listOf("com.android.application", "com.android.library").forEach { id ->
            pluginManager.withPlugin(id) {
                dependencies.add("lintChecks", project(lintRules))
            }
        }
    }
}

// Robolectric's android-all jars, one per SDK the JVM tests run on. Resolved
// through Gradle, so gradle/verification-metadata.xml checks them like every
// other dependency, then listed in a robolectric-deps.properties file that
// Robolectric reads instead of downloading: no test fetches an unverified
// jar of its own, and a test on an SDK missing here fails rather than
// download one. These are Robolectric 4.18.1's names for SDK 29, 30, 33, 34
// and 35. One configuration each, since Gradle would otherwise resolve the
// versions of one module to one.
val robolectricAndroidAllVersions = listOf(
    "10-robolectric-5803371-i7",
    "11-robolectric-6757853-i7",
    "13-robolectric-9030017-i7",
    "14-robolectric-10818077-i7",
    "15-robolectric-14663667-2-i7",
)
val robolectricAndroidAll: Map<String, Configuration> = robolectricAndroidAllVersions.associateWith { version ->
    configurations.create("robolectricAndroidAll${version.substringBefore('-')}") {
        isCanBeConsumed = false
        isTransitive = false
    }.also { configuration ->
        dependencies.add(configuration.name, "org.robolectric:android-all-instrumented:$version")
    }
}
val robolectricDependencies = layout.buildDirectory.file("robolectric/robolectric-deps.properties")
val writeRobolectricDependencies by tasks.registering {
    description = "Lists the verified Robolectric android-all jars for the JVM tests"
    val jars = robolectricAndroidAll.mapValues { (_, configuration) -> configuration.incoming.files }
    jars.values.forEach { inputs.files(it) }
    val output = robolectricDependencies
    outputs.file(output)
    doLast {
        val lines = jars.map { (version, files) ->
            "org.robolectric\\:android-all-instrumented\\:$version=${files.singleFile.absolutePath}"
        }
        output.get().asFile.apply {
            parentFile.mkdirs()
            writeText(lines.joinToString("\n", postfix = "\n"))
        }
    }
}
subprojects {
    tasks.withType<Test>().configureEach {
        dependsOn(writeRobolectricDependencies)
        systemProperty("robolectric-deps.properties", robolectricDependencies.get().asFile.path)
    }
}
