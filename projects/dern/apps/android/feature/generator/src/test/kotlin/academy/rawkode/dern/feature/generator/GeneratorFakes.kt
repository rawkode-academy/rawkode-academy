package academy.rawkode.dern.feature.generator

import academy.rawkode.dern.core.GeneratedSecretInfo
import academy.rawkode.dern.core.GeneratorHistoryInfo
import academy.rawkode.dern.core.GeneratorStrengthInfo
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

val sampleStrength = GeneratorStrengthInfo(
    theoreticalBits = 120.0,
    shannonBits = 90.0,
    effectiveBits = 110.0,
    level = "strong",
    poolSize = 94u,
)

/** A Rust stand-in that records what it was asked and keeps a history like Rust's. */
class FakeGeneratorSource : GeneratorSource {
    data class Generated(val request: GeneratorRequest, val record: Boolean)

    val generated = mutableListOf<Generated>()
    val measured = mutableListOf<String>()
    val measuredInputs = mutableListOf<SecretInput>()
    val stored = mutableListOf<GeneratorHistoryInfo>()
    var historyReads = 0
    var failWith: DernFailure? = null
    private var counter = 0

    override suspend fun generate(request: GeneratorRequest, record: Boolean): GeneratedSecretInfo {
        failWith?.let { throw it }
        generated += Generated(request, record)
        counter++
        val info = when (request) {
            is GeneratorRequest.Secret -> GeneratedSecretInfo(
                kind = "password",
                value = "generated-$counter",
                publicValue = null,
                fingerprint = null,
                strength = sampleStrength,
            )
            is GeneratorRequest.SshKey -> {
                val type = if (request.algorithm == SshKeyAlgorithm.MLDSA44_ED25519) "ssh-mldsa44-ed25519" else "ssh-ed25519"
                GeneratedSecretInfo(
                    kind = "sshKey",
                    value = "-----BEGIN OPENSSH PRIVATE KEY-----\nkey-$counter\n-----END OPENSSH PRIVATE KEY-----",
                    publicValue = "$type AAAA$counter ${request.comment}",
                    fingerprint = "SHA256:fingerprint-$counter",
                    strength = sampleStrength,
                )
            }
        }
        if (record) {
            stored.add(0, GeneratorHistoryInfo("entry-$counter", info.kind, info.value, null, 1_700_000_000uL))
        }
        return info
    }

    override suspend fun history(limit: UInt): List<GeneratorHistoryInfo> {
        historyReads++
        return stored.take(limit.toInt())
    }

    override suspend fun clearHistory() {
        stored.clear()
    }

    override suspend fun measure(secret: SecretInput): GeneratorStrengthInfo {
        measuredInputs += secret
        measured += secret.use { String(it) }
        return sampleStrength.copy(effectiveBits = measured.last().length.toDouble())
    }
}

/** The defaults document, in memory. */
class FakeDefaults(var stored: String? = null) : GeneratorDefaultsStore {
    override fun load(): String? = stored

    override fun save(json: String?) {
        stored = json
    }
}

/** A copy API that records each copy and whether it was a secret. */
class FakeClipboard : SensitiveClipboard {
    data class Copy(val kind: SecretCopyKind?, val value: String)

    val copies = mutableListOf<Copy>()
    override val expiry: StateFlow<Long?> = MutableStateFlow(null)

    override suspend fun copyField(vault: String, item: String, field: String) = error("not used")

    override suspend fun copySecret(kind: SecretCopyKind, value: String) {
        copies += Copy(kind, value)
    }

    override suspend fun copyPublic(value: String) {
        copies += Copy(null, value)
    }

    override suspend fun clearNow() = Unit

    override suspend fun refresh() = Unit
}

/** Everything the generator needs, as fakes. */
class GeneratorFakes(defaults: String? = null) {
    val source = FakeGeneratorSource()
    val defaults = FakeDefaults(defaults)
    val clipboard = FakeClipboard()
    val lockEpoch = MutableStateFlow(0L)
    val dependencies = GeneratorDependencies(source, this.defaults, clipboard, lockEpoch)
}
