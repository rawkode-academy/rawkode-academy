package academy.rawkode.dern.lint

import com.android.tools.lint.detector.api.Context

/** The kinds of module Dern's guards tell apart (design §2). */
internal enum class DernModule {
    /** `:feature:*`: screens. The strictest rules apply. */
    Feature,

    /** `:core:data`: the repository over the Rust core. */
    CoreData,

    /** Any other `:core:*` module. */
    Core,

    /** `:app`, and `:platform` while it holds the moved Kotlin: the platform adapters. */
    App,

    /** Anything else (`:bindings`, a test fixture). */
    Other,
    ;

    val isApp: Boolean
        get() = this == App

    companion object {
        /**
         * Classifies the module being linted by its Gradle path (`:feature:vaults`),
         * or, outside Gradle, by its project name (`feature-vaults`).
         */
        fun of(context: Context): DernModule {
            val path = context.project.buildModule?.modulePath ?: context.project.name
            return fromPath(path)
        }

        internal fun fromPath(path: String): DernModule {
            val name = path.trim(':').replace(':', '-')
            return when {
                name.startsWith("feature-") -> Feature
                name == "core-data" -> CoreData
                name.startsWith("core-") -> Core
                name == "app" || name == "platform" -> App
                else -> Other
            }
        }
    }
}
