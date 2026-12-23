package academy.rawkode.dern.adapters

import academy.rawkode.dern.core.GeneratedSecretInfo
import academy.rawkode.dern.core.GeneratorParams
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.feature.generator.GeneratorDefaultsStore
import academy.rawkode.dern.feature.generator.GeneratorKind
import academy.rawkode.dern.feature.generator.GeneratorRequest
import academy.rawkode.dern.feature.generator.GeneratorSettings
import academy.rawkode.dern.feature.vaults.FieldGeneration
import academy.rawkode.dern.feature.vaults.FieldGenerator
import academy.rawkode.dern.feature.vaults.ItemSecretGenerator
import academy.rawkode.dern.feature.vaults.SshKeyDefaults

/**
 * The item editor's "Generate", with the generator tab's saved options
 * (the `generatorPrefsJson` document), all of it made in Rust: `generate`
 * is `generate_secret` and `generateSshKey` is WP-C7's `generate_ssh_key`,
 * which makes the post-quantum `ssh-mldsa44-ed25519` keypair too. What the
 * user asks the editor for is recorded in the generator history.
 */
class SavedSettingsItemSecretGenerator(
    private val defaults: GeneratorDefaultsStore,
    private val generateSecret: suspend (params: GeneratorParams, domain: String?, record: Boolean) -> GeneratedSecretInfo,
    private val generateKeypair: suspend (algorithm: SshKeyAlgorithm, comment: String) -> GeneratedSecretInfo,
) : ItemSecretGenerator {
    /** Over the repository's Rust calls. */
    constructor(repository: DernRepository, defaults: GeneratorDefaultsStore) : this(
        defaults = defaults,
        generateSecret = { params, domain, record -> repository.generateSecret(params, domain, record) },
        generateKeypair = { algorithm, comment ->
            repository.generateSshKey(algorithm, comment, domain = null, recordInHistory = true)
        },
    )

    private fun settings(): GeneratorSettings = GeneratorSettings.fromJson(defaults.load()) ?: GeneratorSettings()

    override fun sshDefaults(): SshKeyDefaults {
        val settings = settings()
        val algorithm = if (settings.sshKind == GeneratorKind.SshMldsa44Ed25519) {
            SshKeyAlgorithm.MLDSA44_ED25519
        } else {
            SshKeyAlgorithm.ED25519
        }
        return SshKeyDefaults(algorithm, settings.sshComment)
    }

    override fun describe(generator: FieldGenerator): String {
        val settings = settings()
        return when (generator) {
            FieldGenerator.Password -> "${settings.passwordLength} characters"
            FieldGenerator.Passphrase ->
                "${settings.passphraseWords} words, separated by “${settings.passphraseSeparator}”"
            FieldGenerator.Pin -> "${settings.pinLength} digits"
            FieldGenerator.ApiToken -> "${settings.tokenFormat.label}, ${settings.tokenByteLength} bytes"
        }
    }

    override suspend fun generate(generation: FieldGeneration, domain: String?, record: Boolean): GeneratedSecretInfo {
        val settings = settings()
        val kind = when (generation) {
            FieldGeneration.SavedDefault -> settings.kind.takeUnless { it.isSshKey } ?: GeneratorKind.Password
            FieldGeneration.PasswordOrPassphrase ->
                if (settings.kind == GeneratorKind.Passphrase) GeneratorKind.Passphrase else GeneratorKind.Password
            is FieldGeneration.Of -> when (generation.generator) {
                FieldGenerator.Password -> GeneratorKind.Password
                FieldGenerator.Passphrase -> GeneratorKind.Passphrase
                FieldGenerator.Pin -> GeneratorKind.Pin
                FieldGenerator.ApiToken -> GeneratorKind.ApiToken
            }
            FieldGeneration.SshKeypair -> throw IllegalArgumentException("an SSH keypair comes from generateSshKey")
        }
        val request = settings.copy(kind = kind).request()
        check(request is GeneratorRequest.Secret) { "a field secret is never an SSH key" }
        return generateSecret(request.params, domain, record)
    }

    override suspend fun generateSshKey(algorithm: SshKeyAlgorithm, comment: String): GeneratedSecretInfo =
        generateKeypair(algorithm, comment)
}
