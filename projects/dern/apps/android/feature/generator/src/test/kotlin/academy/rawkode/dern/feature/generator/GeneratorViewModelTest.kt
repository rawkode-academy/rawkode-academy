package academy.rawkode.dern.feature.generator

import academy.rawkode.dern.core.GeneratorParams
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** The generator's behaviour over a fake Rust source. */
@OptIn(ExperimentalCoroutinesApi::class)
class GeneratorViewModelTest {
    @Before
    fun mainDispatcher() {
        Dispatchers.setMain(UnconfinedTestDispatcher())
    }

    @After
    fun resetMainDispatcher() {
        Dispatchers.resetMain()
    }

    private fun viewModel(fakes: GeneratorFakes) = GeneratorViewModel(fakes.dependencies)

    @Test
    fun theScreenOpensWithAnUnrecordedValueAndTheHistory() {
        val fakes = GeneratorFakes()
        val viewModel = viewModel(fakes)

        assertEquals(listOf(false), fakes.source.generated.map { it.record })
        assertEquals("generated-1", viewModel.state.value.output?.value)
        assertEquals(1, fakes.source.historyReads)
    }

    @Test
    fun optionChangesDoNotRecordHistoryWhileRegenerateAndRecordDoes() {
        val fakes = GeneratorFakes()
        val viewModel = viewModel(fakes)

        viewModel.onEvent(GeneratorEvent.ChangeSettings { it.copy(passwordLength = 32) })
        viewModel.onEvent(GeneratorEvent.ChangeSettings { it.copy(symbols = false) })
        viewModel.onEvent(GeneratorEvent.SelectKind(GeneratorKind.Passphrase))
        viewModel.onEvent(GeneratorEvent.ChangeSettings { it.copy(passphraseWords = 8) })
        assertEquals(5, fakes.source.generated.size)
        assertTrue("no option change records", fakes.source.generated.none { it.record })
        assertTrue(viewModel.state.value.history.isEmpty())

        viewModel.onEvent(GeneratorEvent.RegenerateAndRecord)

        assertTrue(fakes.source.generated.last().record)
        assertEquals(1, fakes.source.generated.count { it.record })
        val history = viewModel.state.value.history
        assertEquals(1, history.size)
        assertEquals(viewModel.state.value.output?.value, history.single().value)
        assertEquals("Passphrase", GeneratorKind.Passphrase.label)
        val request = fakes.source.generated.last().request as GeneratorRequest.Secret
        assertEquals(8u, (request.params as GeneratorParams.Passphrase).words)
    }

    @Test
    fun anUnchangedOptionGeneratesNothing() {
        val fakes = GeneratorFakes()
        val viewModel = viewModel(fakes)

        viewModel.onEvent(GeneratorEvent.ChangeSettings { it.copy(passwordLength = 20) })

        assertEquals(1, fakes.source.generated.size)
    }

    @Test
    fun theHybridSshKindAsksRustForAnMldsaKeypair() {
        val fakes = GeneratorFakes()
        val viewModel = viewModel(fakes)

        viewModel.onEvent(GeneratorEvent.ChangeSettings { it.copy(sshComment = " alice@phone ") })
        viewModel.onEvent(GeneratorEvent.SelectKind(GeneratorKind.SshMldsa44Ed25519))

        assertEquals(
            GeneratorRequest.SshKey(SshKeyAlgorithm.MLDSA44_ED25519, "alice@phone"),
            fakes.source.generated.last().request,
        )
        val output = viewModel.state.value.output!!
        assertEquals(GeneratorKind.SshMldsa44Ed25519, output.kind)
        assertTrue(output.publicKey!!.startsWith("ssh-mldsa44-ed25519 "))
        assertEquals(GeneratorKind.SshMldsa44Ed25519, viewModel.state.value.settings.sshKind)

        viewModel.onEvent(GeneratorEvent.SelectKind(GeneratorKind.SshEd25519))
        assertEquals(
            GeneratorRequest.SshKey(SshKeyAlgorithm.ED25519, "alice@phone"),
            fakes.source.generated.last().request,
        )
    }

    @Test
    fun copiesGoThroughTheSensitiveClipboardAndThePublicKeyIsNotASecret() {
        val fakes = GeneratorFakes()
        val viewModel = viewModel(fakes)
        viewModel.onEvent(GeneratorEvent.RegenerateAndRecord)
        val entry = viewModel.state.value.history.single()

        viewModel.onEvent(GeneratorEvent.CopyOutput)
        viewModel.onEvent(GeneratorEvent.CopyHistoryEntry(entry.id))
        viewModel.onEvent(GeneratorEvent.SelectKind(GeneratorKind.SshMldsa44Ed25519))
        viewModel.onEvent(GeneratorEvent.CopyOutput)
        viewModel.onEvent(GeneratorEvent.CopyPublicKey)

        val output = viewModel.state.value.output!!
        assertEquals(
            listOf(
                FakeClipboard.Copy(SecretCopyKind.GENERATED_SECRET, entry.value),
                FakeClipboard.Copy(SecretCopyKind.GENERATED_SECRET, entry.value),
                FakeClipboard.Copy(SecretCopyKind.GENERATED_SECRET, output.value),
                FakeClipboard.Copy(null, output.publicKey!!),
            ),
            fakes.clipboard.copies,
        )
    }

    @Test
    fun clearingTheHistoryAsksRustAndEmptiesTheList() {
        val fakes = GeneratorFakes()
        val viewModel = viewModel(fakes)
        viewModel.onEvent(GeneratorEvent.RegenerateAndRecord)
        viewModel.onEvent(GeneratorEvent.RegenerateAndRecord)
        assertEquals(2, viewModel.state.value.history.size)

        viewModel.onEvent(GeneratorEvent.ClearHistory)

        assertTrue(viewModel.state.value.history.isEmpty())
        assertTrue(fakes.source.stored.isEmpty())
    }

    @Test
    fun aLockDropsTheOutputTheHistoryAndTheCheckersResult() {
        val fakes = GeneratorFakes()
        val viewModel = viewModel(fakes)
        viewModel.onEvent(GeneratorEvent.RegenerateAndRecord)
        viewModel.onEvent(GeneratorEvent.CheckStrength(SecretInput.adopt("hunter2".toCharArray())))
        assertNotNull(viewModel.state.value.output)
        assertNotNull(viewModel.state.value.checkedStrength)

        fakes.lockEpoch.value = 1

        val state = viewModel.state.value
        assertNull(state.output)
        assertTrue(state.history.isEmpty())
        assertNull(state.checkedStrength)
    }

    @Test
    fun aLockedFailureDropsTheSecretsWithoutANotice() {
        val fakes = GeneratorFakes()
        val viewModel = viewModel(fakes)
        fakes.source.failWith = DernFailure.Locked()

        viewModel.onEvent(GeneratorEvent.RegenerateAndRecord)

        assertNull(viewModel.state.value.output)
        assertFalse(viewModel.state.value.recording)
    }

    @Test
    fun saveAsDefaultStoresTheOptionsOnScreenAndResetForgetsThem() {
        val fakes = GeneratorFakes()
        val viewModel = viewModel(fakes)
        viewModel.onEvent(GeneratorEvent.SelectKind(GeneratorKind.Pin))
        viewModel.onEvent(GeneratorEvent.ChangeSettings { it.copy(pinLength = 8) })

        viewModel.onEvent(GeneratorEvent.SaveDefaults)

        val saved = GeneratorSettings.fromJson(fakes.defaults.stored)!!
        assertEquals(GeneratorKind.Pin, saved.kind)
        assertEquals(8, saved.pinLength)
        assertEquals("a reopened generator starts from the defaults", saved, viewModel(fakes).state.value.settings)

        val before = fakes.source.generated.size
        viewModel.onEvent(GeneratorEvent.ResetDefaults)

        assertNull(fakes.defaults.stored)
        assertEquals(GeneratorSettings(), viewModel.state.value.settings)
        assertEquals("reset generates for the built-in options", before + 1, fakes.source.generated.size)
        assertTrue(fakes.source.generated.none { it.record })
    }

    @Test
    fun theCheckerMeasuresInRustAndWipesWhatWasTyped() {
        val fakes = GeneratorFakes()
        val viewModel = viewModel(fakes)
        val typed = "correct horse".toCharArray()

        viewModel.onEvent(GeneratorEvent.CheckStrength(SecretInput.adopt(typed)))

        assertEquals(listOf("correct horse"), fakes.source.measured)
        assertEquals(13.0, viewModel.state.value.checkedStrength!!.effectiveBits, 0.0)
        assertTrue(typed.all { it == '\u0000' })
        assertTrue(fakes.source.measuredInputs.single().isWiped)

        val empty = SecretInput.empty()
        viewModel.onEvent(GeneratorEvent.CheckStrength(empty))
        assertNull(viewModel.state.value.checkedStrength)
        assertTrue(empty.isWiped)
        assertEquals("an empty field is not measured", 1, fakes.source.measured.size)
    }

    @Test
    fun valuesNeverShowInLogsThroughToString() {
        val fakes = GeneratorFakes()
        val viewModel = viewModel(fakes)
        viewModel.onEvent(GeneratorEvent.RegenerateAndRecord)

        val printed = viewModel.state.value.toString()

        assertFalse(printed.contains("generated-"))
    }
}
