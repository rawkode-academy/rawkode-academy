package academy.rawkode.dern.feature.lock

import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.security.SecretInput
import android.os.Looper
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.viewModelScope
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.launch
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

/** The lock screen's logic, over a fake unlock source. */
@RunWith(AndroidJUnit4::class)
class LockViewModelTest {
    private val store = ViewModelStore()
    private val source = FakeUnlockSource()
    private val viewModel = viewModelOver(source)
    private val effects = mutableListOf<LockEffect>()

    init {
        viewModel.viewModelScope.launch { viewModel.effects.collect { effects += it } }
    }

    @After
    fun tearDown() = store.clear()

    private fun viewModelOver(source: UnlockSource): LockViewModel =
        ViewModelProvider.create(store, LockViewModel.factory(source))["$source", LockViewModel::class]

    private fun idle() = shadowOf(Looper.getMainLooper()).idle()

    private fun secret(text: String) = SecretInput.adopt(text.toCharArray())

    @Test
    fun loadingReadsHowTheKeyringOpens() {
        source.method = UnlockMethod.DEVICE_KEY

        viewModel.onEvent(LockEvent.Load)
        idle()

        assertEquals(UnlockMethod.DEVICE_KEY, viewModel.state.value.method)
    }

    @Test
    fun aMethodRustCannotNameFallsBackToThePassphraseWithoutAPrompt() {
        source.methodFailure = DernFailure.Failed("no keyring")

        viewModel.onEvent(LockEvent.Load)
        idle()

        assertEquals(UnlockMethod.PASSPHRASE, viewModel.state.value.method)
        assertTrue("nothing was unlocked or prompted", source.unlocks.isEmpty())
    }

    @Test
    fun aWrongPassphraseShowsRustsMessageAndIsWiped() {
        val input = secret("wrong")

        viewModel.onEvent(LockEvent.UnlockWithPassphrase(input))
        idle()

        assertEquals(listOf(UnlockMethod.PASSPHRASE to "wrong"), source.unlocks)
        assertEquals(FakeUnlockSource.WRONG_PASSPHRASE_TEXT, viewModel.state.value.message)
        assertFalse(viewModel.state.value.unlocking)
        assertTrue(input.isWiped)
        assertTrue(effects.isEmpty())
    }

    @Test
    fun theBackoffMessageIsShownAsRustWordsIt() {
        source.failure = DernFailure.Failed(FakeUnlockSource.BACKOFF_TEXT)

        viewModel.onEvent(LockEvent.UnlockWithPassphrase(secret("wrong")))
        idle()

        assertEquals(FakeUnlockSource.BACKOFF_TEXT, viewModel.state.value.message)
    }

    @Test
    fun aFailureWithoutUserSafeTextShowsAFixedText() {
        val unsafe = object : UnlockSource {
            override suspend fun unlockMethod() = UnlockMethod.PASSPHRASE

            override suspend fun unlock(method: UnlockMethod, passphrase: SecretInput?) {
                throw IllegalArgumentException("internal detail")
            }
        }
        val other = viewModelOver(unsafe)
        val input = secret("anything")

        other.onEvent(LockEvent.UnlockWithPassphrase(input))
        idle()

        assertEquals(LockViewModel.GENERIC_FAILURE_TEXT, other.state.value.message)
        assertTrue("wiped even when the source did not", input.isWiped)
    }

    @Test
    fun aSuccessfulUnlockClearsTheMessageAndSaysUnlockedOnce() {
        viewModel.onEvent(LockEvent.UnlockWithPassphrase(secret("wrong")))
        idle()

        viewModel.onEvent(LockEvent.UnlockWithPassphrase(secret("correct horse")))
        idle()

        assertNull(viewModel.state.value.message)
        assertFalse(viewModel.state.value.unlocking)
        assertEquals(listOf<LockEffect>(LockEffect.Unlocked), effects)
    }

    @Test
    fun theDeviceKeyUnlocksWithoutAPassphrase() {
        source.method = UnlockMethod.DEVICE_KEY

        viewModel.onEvent(LockEvent.UnlockWithDeviceKey)
        idle()

        assertEquals(listOf(UnlockMethod.DEVICE_KEY to null), source.unlocks)
        assertEquals(listOf<LockEffect>(LockEffect.Unlocked), effects)
    }

    @Test
    fun aSecondUnlockWhileOneRunsIsDroppedAndItsPassphraseWiped() {
        val gate = CompletableDeferred<Unit>()
        source.gate = gate
        viewModel.onEvent(LockEvent.UnlockWithPassphrase(secret("wrong")))
        idle()
        assertTrue(viewModel.state.value.unlocking)

        val second = secret("correct horse")
        viewModel.onEvent(LockEvent.UnlockWithPassphrase(second))
        idle()

        assertTrue(second.isWiped)
        assertEquals(1, source.unlocks.size)
        gate.complete(Unit)
        idle()
        assertFalse(viewModel.state.value.unlocking)
    }
}
