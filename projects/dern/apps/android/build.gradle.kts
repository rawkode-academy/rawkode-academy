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
