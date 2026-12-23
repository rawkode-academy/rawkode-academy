package academy.rawkode.dern.adapters

import academy.rawkode.dern.core.GeneratedSecretInfo
import academy.rawkode.dern.core.GeneratorParams
import academy.rawkode.dern.core.GeneratorStrengthInfo
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.feature.generator.GeneratorDefaultsStore
import academy.rawkode.dern.feature.generator.GeneratorKind
import academy.rawkode.dern.feature.generator.GeneratorSettings
import academy.rawkode.dern.feature.vaults.FieldGeneration
import academy.rawkode.dern.feature.vaults.FieldGenerator
import academy.rawkode.dern.feature.vaults.SshKeyDefaults
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/**
 * The editor's "Generate" uses the generator tab's saved options and asks
 * Rust for every value; the SSH keypair goes to WP-C7's `generate_ssh_key`.
 */
@RunWith(RobolectricTestRunner::class)
class SavedSettingsItemSecretGeneratorTest {
    private val secrets = mutableListOf<Pair<GeneratorParams, String?>>()
    private val recorded = mutableListOf<Boolean>()
    private val keypairs = mutableListOf<Pair<SshKeyAlgorithm, String>>()
    private var saved: String? = null

    private val strength = GeneratorStrengthInfo(100.0, 90.0, 95.0, "strong", 94u)

    private val generator = SavedSettingsItemSecretGenerator(
        defaults = object : GeneratorDefaultsStore {
            override fun load(): String? = saved

            override fun save(json: String?) = Unit
        },
        generateSecret = { params, domain, record ->
            secrets += params to domain
            recorded += record
            GeneratedSecretInfo("password", "from-rust", null, null, strength)
        },
        generateKeypair = { algorithm, comment ->
            keypairs += algorithm to comment
            GeneratedSecretInfo("sshKey", "private", "ssh-mldsa44-ed25519 AAAA", "SHA256:x", strength)
        },
    )

    @Test
    fun withoutSavedOptionsAFieldGetsTheDefaultPassword() {
        val generated = runBlocking { generator.generate(FieldGeneration.PasswordOrPassphrase, "https://forge.example", record = true) }

        assertEquals("from-rust", generated.value)
        val (params, domain) = secrets.single()
        assertTrue(params is GeneratorParams.Password)
        assertEquals(20u, (params as GeneratorParams.Password).length)
        assertEquals("https://forge.example", domain)
    }

    @Test
    fun theSavedOptionsShapeEveryKind() {
        saved = GeneratorSettings(kind = GeneratorKind.Passphrase, passphraseWords = 7, pinLength = 8).toJson()

        runBlocking {
            generator.generate(FieldGeneration.PasswordOrPassphrase, null, record = false)
            generator.generate(FieldGeneration.Of(FieldGenerator.Pin), null, record = true)
            generator.generate(FieldGeneration.SavedDefault, null, record = true)
        }

        assertEquals("only what was asked for is recorded", listOf(false, true, true), recorded)
        val kinds = secrets.map { it.first }
        assertEquals(7u, (kinds[0] as GeneratorParams.Passphrase).words)
        assertEquals(8u, (kinds[1] as GeneratorParams.Pin).length)
        assertTrue(kinds[2] is GeneratorParams.Passphrase)
        assertEquals("8 digits", generator.describe(FieldGenerator.Pin))
    }

    @Test
    fun theSshDefaultsFollowTheSavedPostQuantumChoiceAndTheKeypairComesFromRust() {
        saved = GeneratorSettings(sshKind = GeneratorKind.SshMldsa44Ed25519, sshComment = "alice@phone").toJson()

        assertEquals(SshKeyDefaults(SshKeyAlgorithm.MLDSA44_ED25519, "alice@phone"), generator.sshDefaults())
        val keypair = runBlocking { generator.generateSshKey(SshKeyAlgorithm.MLDSA44_ED25519, "alice@phone") }

        assertEquals(listOf(SshKeyAlgorithm.MLDSA44_ED25519 to "alice@phone"), keypairs)
        assertEquals("ssh-mldsa44-ed25519 AAAA", keypair.publicValue)
        assertTrue("no secret generator call for a keypair", secrets.isEmpty())
    }

    @Test
    fun aSavedSshDefaultKindStillGivesAFieldAPassword() {
        saved = GeneratorSettings(kind = GeneratorKind.SshEd25519).toJson()

        runBlocking { generator.generate(FieldGeneration.SavedDefault, null, record = true) }

        assertTrue(secrets.single().first is GeneratorParams.Password)
        assertEquals(SshKeyAlgorithm.ED25519, generator.sshDefaults().algorithm)
    }
}
