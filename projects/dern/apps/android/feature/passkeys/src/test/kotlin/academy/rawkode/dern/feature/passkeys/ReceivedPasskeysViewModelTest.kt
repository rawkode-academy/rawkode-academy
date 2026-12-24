package academy.rawkode.dern.feature.passkeys

import academy.rawkode.dern.core.PasskeyChoice
import academy.rawkode.dern.core.PasskeyChoiceOutcome
import academy.rawkode.dern.core.ReceivedPasskey
import academy.rawkode.dern.core.ReceivedPasskeyStatus
import academy.rawkode.dern.data.DernFailure
import android.os.Looper
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

private const val PERSONAL = "at:space/personal"
private const val TEAM = "at:space/team"

/** Sorting received passkeys: nothing is saved without a vault the user saw, and nothing is forgotten silently. */
@RunWith(RobolectricTestRunner::class)
@Config(manifest = Config.NONE)
class ReceivedPasskeysViewModelTest {
    private val harness = PasskeysHarness()
    private val owner = object : ViewModelStoreOwner {
        override val viewModelStore = ViewModelStore()
    }
    private lateinit var transfers: FakeTransfers

    @After
    fun clearStore() = owner.viewModelStore.clear()

    private fun viewModel(vararg passkeys: ReceivedPasskey): ReceivedPasskeysViewModel {
        transfers = FakeTransfers(passkeys.toList())
        val model = ViewModelProvider.create(
            owner,
            viewModelFactory { initializer { ReceivedPasskeysViewModel(transfers, harness.service) } },
        )[ReceivedPasskeysViewModel::class]
        settle(model)
        return model
    }

    private fun settle(model: ReceivedPasskeysViewModel) {
        repeat(500) {
            shadowOf(Looper.getMainLooper()).idle()
            if (!model.state.value.busy && !model.state.value.loading) return
            Thread.sleep(5)
        }
        throw AssertionError("the state never settled: ${model.state.value}")
    }

    @Test
    fun theOtherAppsVaultsBecomeGroupsAndTheirNamesakesTheFirstChoice() {
        val model = viewModel(
            received(1, listOf("personal")),
            received(2, listOf("Clients")),
            received(3, listOf("personal")),
            received(4),
        )
        val state = model.state.value

        assertEquals(listOf("personal", "Clients", null), state.groups.map { it.name })
        assertEquals("only a namesake is chosen for the user", mapOf(1u to PERSONAL, 3u to PERSONAL), state.choices)
        assertEquals(2, state.chosen)
        assertTrue("nothing is saved yet", transfers.saves.isEmpty())
    }

    @Test
    fun theOnlyVaultIsTheFirstChoiceForEverything() {
        harness.client.vaults = harness.client.vaults.filter { it.reference != TEAM }
        val model = viewModel(received(1), received(2, listOf("Clients")))

        assertEquals(mapOf(1u to PERSONAL, 2u to PERSONAL), model.state.value.choices)
    }

    @Test
    fun accountsTellVaultsOfOneNameApart() {
        val model = viewModel(
            received(1, listOf("Private"), account = "ada"),
            received(2, listOf("Private"), account = "bob"),
        )

        assertEquals(listOf("Private, ada", "Private, bob"), model.state.value.groups.map { it.name })
    }

    @Test
    fun oneTransferGoesToSeveralVaultsAndOnlyWhereItWasSent() {
        val model = viewModel(received(1), received(2), received(3))
        val group = model.state.value.groups.single()

        model.chooseForGroup(group, TEAM)
        model.chooseForPasskey(group.passkeys[0], PERSONAL)
        model.chooseForPasskey(group.passkeys[1], null)
        model.save()
        settle(model)

        assertEquals(listOf(listOf(PasskeyChoice(1u, PERSONAL), PasskeyChoice(3u, TEAM))), transfers.saves)
        assertEquals(2, model.state.value.saved)
        assertEquals("the one left out still waits", listOf(2u), model.state.value.passkeys.map { it.id })
    }

    @Test
    fun aPasskeyThatFailsStaysWithItsReasonAndItsVault() {
        val model = viewModel(received(1), received(2))
        transfers.outcomes[2u] = PasskeyChoiceOutcome.NOT_SAVED
        model.chooseForGroup(model.state.value.groups.single(), TEAM)

        model.save()
        settle(model)

        val state = model.state.value
        assertEquals(1, state.saved)
        assertEquals(mapOf(2u to PasskeyChoiceOutcome.NOT_SAVED), state.problems)
        assertEquals(1, state.chosen)

        transfers.outcomes.clear()
        model.save()
        settle(model)
        assertEquals(2, model.state.value.saved)
        assertTrue(model.state.value.passkeys.isEmpty())
        assertTrue(model.state.value.problems.isEmpty())
    }

    @Test
    fun aSaveThatFailsAsAWholeLosesNothing() {
        val model = viewModel(received(1))
        transfers.saveFailure = DernFailure.Failed("offline")
        model.chooseForGroup(model.state.value.groups.single(), TEAM)

        model.save()
        settle(model)

        assertEquals("offline", model.state.value.error)
        assertEquals(1, model.state.value.chosen)
        assertEquals(1, transfers.waiting.size)
    }

    @Test
    fun finishingAsksBeforePasskeysAreLeftOut() {
        val model = viewModel(received(1), received(2, status = ReceivedPasskeyStatus.BAD_KEY))
        var closed = false

        model.finish { closed = true }
        settle(model)
        assertTrue(model.state.value.confirmingForget)
        assertEquals(2, model.state.value.leftBehind)
        assertFalse(closed)
        assertEquals(0, transfers.forgotten)

        model.forget { closed = true }
        settle(model)
        assertTrue(closed)
        assertEquals(1, transfers.forgotten)
    }

    @Test
    fun finishingWithOnlyPasskeysDernHasAsksNothing() {
        val model = viewModel(received(1, status = ReceivedPasskeyStatus.STORED))
        var closed = false

        model.finish { closed = true }
        settle(model)

        assertTrue(closed)
        assertEquals(1, transfers.forgotten)
    }
}
