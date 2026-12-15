package academy.rawkode.dern.feature.generator

import academy.rawkode.dern.core.GeneratedSecretInfo
import academy.rawkode.dern.core.GeneratorHistoryInfo
import academy.rawkode.dern.core.GeneratorStrengthInfo
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.PreferencesStore
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.flow.StateFlow

/**
 * The Rust calls the generator makes, a narrow view of [DernRepository] so
 * the screen's tests run without the core. Everything is generated and
 * measured in Rust: Kotlin has no randomness, wordlist or key code.
 */
interface GeneratorSource {
    /** Generates what [request] asks for; with [record], Rust keeps it in the encrypted history. */
    suspend fun generate(request: GeneratorRequest, record: Boolean): GeneratedSecretInfo

    /** The most recent [limit] history entries, newest first. */
    suspend fun history(limit: UInt): List<GeneratorHistoryInfo>

    /** Forgets the whole history. */
    suspend fun clearHistory()

    /** Rust's strength meter over a typed secret, which is wiped afterwards. */
    suspend fun measure(secret: SecretInput): GeneratorStrengthInfo
}

/** [GeneratorSource] over the repository. */
class RepositoryGeneratorSource(private val repository: DernRepository) : GeneratorSource {
    override suspend fun generate(request: GeneratorRequest, record: Boolean): GeneratedSecretInfo =
        when (request) {
            is GeneratorRequest.Secret -> repository.generateSecret(request.params, domain = null, recordInHistory = record)
            is GeneratorRequest.SshKey ->
                repository.generateSshKey(request.algorithm, request.comment, domain = null, recordInHistory = record)
        }

    override suspend fun history(limit: UInt): List<GeneratorHistoryInfo> = repository.generatorHistory(limit)

    override suspend fun clearHistory() = repository.clearGeneratorHistory()

    override suspend fun measure(secret: SecretInput): GeneratorStrengthInfo = repository.measureSecretStrength(secret)
}

/** Where the saved defaults live: the `generatorPrefsJson` document. */
interface GeneratorDefaultsStore {
    /** The stored document, or `null`. */
    fun load(): String?

    /** Stores [json]; `null` forgets the saved defaults. */
    fun save(json: String?)
}

/** [GeneratorDefaultsStore] over the app's preferences, under the Flutter build's key. */
class PreferencesGeneratorDefaults(private val preferences: PreferencesStore) : GeneratorDefaultsStore {
    override fun load(): String? = preferences.generatorPreferencesJson()

    override fun save(json: String?) = preferences.saveGeneratorPreferencesJson(json)
}

/** What the generator screen needs, built once by the app's container. */
class GeneratorDependencies(
    val source: GeneratorSource,
    val defaults: GeneratorDefaultsStore,
    val clipboard: SensitiveClipboard,
    /** The lock epoch: the screen drops every generated value when it moves. */
    val lockEpoch: StateFlow<Long>,
)
