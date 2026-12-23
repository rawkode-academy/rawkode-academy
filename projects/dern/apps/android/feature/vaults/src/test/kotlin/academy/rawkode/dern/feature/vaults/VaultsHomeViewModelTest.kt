package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.VaultList
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** The vaults home: local-first loading, the in-memory search, the lock, and the vault flows. */
@OptIn(ExperimentalCoroutinesApi::class)
class VaultsHomeViewModelTest {
    @Before
    fun setUp() {
        Dispatchers.setMain(UnconfinedTestDispatcher())
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun VaultsHomeViewModel.effects(): List<VaultsEffect> = runBlocking {
        buildList {
            while (true) {
                val next = kotlinx.coroutines.withTimeoutOrNull(50) { effect.first() } ?: break
                add(next)
            }
        }
    }

    @Test
    fun cachedVaultsShowBeforeTheVerifiedListArrives() {
        val fakes = FakeVaults()
        val gate = CompletableDeferred<Unit>()
        fakes.source.verification = gate
        val model = VaultsHomeViewModel(fakes.dependencies)

        assertEquals(listOf("cached"), model.state.value.vaults.map { it.name })
        assertTrue(model.state.value.loaded)
        assertFalse(model.state.value.verified)

        gate.complete(Unit)
        assertEquals(listOf("verified"), model.state.value.vaults.map { it.name })
        assertTrue(model.state.value.verified)
    }

    @Test
    fun searchFiltersInMemoryWithoutCallingRustPerKeystroke() {
        val fakes = FakeVaults(
            FakeVaultsSource(
                index = listOf(
                    searchItem("GitHub", urls = listOf("https://github.com")),
                    searchItem("Bank", tags = listOf("finance")),
                    searchItem("Old bank", tags = listOf("finance"), trashed = true),
                ),
            ),
        )
        val model = VaultsHomeViewModel(fakes.dependencies)
        val readsAfterLoad = fakes.source.count("searchIndex")
        val callsAfterLoad = fakes.source.calls.size

        for (query in listOf("g", "gi", "git", "github.com", "fin", "FINANCE", "")) model.onQueryChange(query)
        model.onQueryChange("fin")

        assertEquals(listOf("Bank"), model.state.value.hits.map { it.name })
        assertEquals(readsAfterLoad, fakes.source.count("searchIndex"))
        assertEquals("typing calls nothing in Rust", callsAfterLoad, fakes.source.calls.size)
    }

    @Test
    fun theListFollowsTheChosenVaultAndType() {
        val work = vault("work")
        val fakes = FakeVaults(
            FakeVaultsSource(
                verified = listOf(vault("personal"), work),
                index = listOf(
                    searchItem("zeta"),
                    searchItem("Alpha", favorite = true),
                    searchItem("Card", kind = "#CreditCard", vault = work.reference),
                    searchItem("Office", vault = work.reference),
                    searchItem("Put away", archived = true),
                    searchItem("Gone", trashed = true),
                ),
            ),
        )
        val model = VaultsHomeViewModel(fakes.dependencies)
        fun names() = model.state.value.items.map { it.name }

        assertEquals(listOf("Alpha", "Card", "Office", "zeta"), names())
        assertEquals(listOf("#Login", "#CreditCard"), model.state.value.kinds)

        model.showVault(work.reference)
        assertEquals(listOf("Card", "Office"), names())
        assertTrue("favourites follow the vault", model.state.value.favourites.isEmpty())
        assertEquals(work.reference, model.state.value.newItemVault)

        model.showKind("#CreditCard")
        assertEquals(listOf("Card"), names())

        model.showKind(null)
        model.showVault(null)
        assertEquals(4, names().size)
    }

    @Test
    fun aNewItemNeverGoesToAVaultThatIsReadOnly() {
        val shared = vault("shared", role = "reader")
        val fakes = FakeVaults(FakeVaultsSource(verified = listOf(shared, vault("personal"))))
        val model = VaultsHomeViewModel(fakes.dependencies)
        model.showVault(shared.reference)

        assertEquals(vault("personal").reference, model.state.value.newItemVault)

        val reader = FakeVaults(FakeVaultsSource(verified = listOf(shared)))
        assertNull(VaultsHomeViewModel(reader.dependencies).state.value.newItemVault)
    }

    @Test
    fun aRowCopiesWhatItsTypeIsOpenedForThroughTheClipboard() {
        val fakes = FakeVaults()
        val model = VaultsHomeViewModel(fakes.dependencies)
        val login = searchItem("GitHub", username = "sam", hasTotp = true)
        val card = searchItem("Card", kind = "#CreditCard")

        assertEquals(listOf("Password", "Username", "Code"), login.quickCopies.map { it.label })
        assertEquals("Number", card.mainCopy?.label)
        assertNull("a note has nothing to copy", searchItem("Note", kind = "#SecureNote").mainCopy)

        login.quickCopies.forEach { model.copy(login, it) }
        model.copy(card, card.mainCopy!!)

        assertEquals(
            listOf("field:password", "public:sam", "secret:TOTP_CODE:482913", "field:number"),
            fakes.clipboard.copies,
        )
    }

    @Test
    fun aLockedHomeCopiesNothing() {
        val fakes = FakeVaults()
        val model = VaultsHomeViewModel(fakes.dependencies)
        val login = searchItem("GitHub")
        fakes.lock()

        model.copy(login, login.mainCopy!!)

        assertTrue(fakes.clipboard.copies.isEmpty())
    }

    @Test
    fun closingTheSearchForgetsWhatWasTyped() {
        val fakes = FakeVaults(FakeVaultsSource(index = listOf(searchItem("GitHub"))))
        val model = VaultsHomeViewModel(fakes.dependencies)
        model.openSearch()
        model.onQueryChange("git")
        assertTrue(model.state.value.searching)

        model.closeSearch()

        assertFalse(model.state.value.searching)
        assertEquals("", model.state.value.query)
        assertTrue(model.state.value.hits.isEmpty())
    }

    @Test
    fun aLockClearsTheSearchIndexAndEverythingShown() {
        val fakes = FakeVaults(FakeVaultsSource(index = listOf(searchItem("GitHub", favorite = true))))
        val model = VaultsHomeViewModel(fakes.dependencies)
        model.onQueryChange("git")
        assertEquals(1, model.indexedItemCount)
        assertEquals(1, model.state.value.hits.size)

        fakes.lock()

        assertEquals(0, model.indexedItemCount)
        assertEquals(VaultsHomeUiState(), model.state.value)
        // Nothing reads or searches again in this session.
        model.onQueryChange("git")
        model.onShown()
        model.onShown()
        assertEquals(VaultsHomeUiState(), model.state.value)
        assertEquals(0, model.indexedItemCount)
    }

    @Test
    fun anAnswerThatArrivesAfterALockIsDropped() {
        val fakes = FakeVaults(FakeVaultsSource(index = listOf(searchItem("GitHub"))))
        val gate = CompletableDeferred<Unit>()
        fakes.source.verification = gate
        val model = VaultsHomeViewModel(fakes.dependencies)

        fakes.lock()
        gate.complete(Unit)

        assertEquals(VaultsHomeUiState(), model.state.value)
        assertEquals(0, model.indexedItemCount)
    }

    @Test
    fun clearingTheViewModelDropsTheIndex() {
        val fakes = FakeVaults(FakeVaultsSource(index = listOf(searchItem("GitHub"))))
        val store = androidx.lifecycle.ViewModelStore()
        val model = androidx.lifecycle.ViewModelProvider.create(
            store,
            VaultsHomeViewModel.factory(fakes.dependencies),
        )[VaultsHomeViewModel::class]
        assertEquals(1, model.indexedItemCount)

        store.clear()

        assertEquals(0, model.indexedItemCount)
    }

    @Test
    fun favouritesTheContactCardAndPendingWritesComeFromTheIndexAndOutbox() {
        val card = searchItem("Me", kind = IDENTITY_KIND, tags = listOf(CONTACT_CARD_TAG))
        val fakes = FakeVaults(
            FakeVaultsSource(
                index = listOf(searchItem("Zed", favorite = true), searchItem("Alpha", favorite = true), card),
            ),
        )
        fakes.source.pending = listOf(
            academy.rawkode.dern.core.PendingWriteSummary("w1", "v", "V", "i", "I", "upsert", null, 0u, null),
        )
        val model = VaultsHomeViewModel(fakes.dependencies)

        assertEquals(listOf("Alpha", "Zed"), model.state.value.favourites.map { it.name })
        assertEquals("Me", model.state.value.contactCard?.name)
        assertEquals(3, model.state.value.activeItemCount)
        assertEquals(1, model.state.value.pendingWrites)
    }

    @Test
    fun joiningShowsTheOwnersFingerprintBeforeJoining() {
        val fakes = FakeVaults()
        val model = VaultsHomeViewModel(fakes.dependencies)
        model.openJoinVault()

        model.checkOwner("  at:space/did:plc:owner/academy.rawkode.dern.vault/shared  ")

        val dialog = model.state.value.dialog as VaultDialog.JoinVault
        assertEquals("ab12 cd34 ef56", dialog.owner?.fingerprint)
        assertEquals("at:space/did:plc:owner/academy.rawkode.dern.vault/shared", dialog.reference)
        assertEquals("nothing joins before the user compares", 0, fakes.source.count("joinVault"))

        model.confirmJoin()

        assertEquals(
            listOf("at:space/did:plc:owner/academy.rawkode.dern.vault/shared" to "ab12 cd34 ef56"),
            fakes.source.joined,
        )
        assertNull(model.state.value.dialog)
        val effects = model.effects()
        assertTrue(VaultsEffect.Message("Joined “joined”") in effects)
        assertTrue(VaultsEffect.ShowVault(vault("joined").reference) in effects)
    }

    @Test
    fun aMatchingCodeConfirmsTheOwnerThenJoins() {
        val fakes = FakeVaults()
        fakes.source.codePassphraseRequired = true
        val exchange = CompletableDeferred<DernFailure?>()
        fakes.source.codeExchange = exchange
        val model = VaultsHomeViewModel(fakes.dependencies)
        model.openJoinVault()
        model.checkOwner("at:space/did:plc:owner/academy.rawkode.dern.vault/shared")

        model.compareCodeInstead()
        val asking = model.state.value.dialog as VaultDialog.JoinVault
        assertEquals(OwnerCode.Reauthenticate(passphraseRequired = true), asking.code)

        model.confirmOwnerWithCode(null)
        val running = model.state.value.dialog as VaultDialog.JoinVault
        assertEquals(OwnerCode.Running, running.code)
        assertEquals("nothing joins while the codes are compared", 0, fakes.source.count("joinVault"))

        exchange.complete(null)

        assertEquals(listOf("did:plc:owner"), fakes.source.codeConfirmed)
        assertEquals(
            listOf("at:space/did:plc:owner/academy.rawkode.dern.vault/shared" to "ab12 cd34 ef56"),
            fakes.source.joined,
        )
        assertNull(model.state.value.dialog)
        assertTrue(VaultsEffect.Message("Confirmed the owner and joined “joined”") in model.effects())
    }

    @Test
    fun aRefusedCodeReturnsToTheFingerprintWithoutJoining() {
        val fakes = FakeVaults()
        val exchange = CompletableDeferred<DernFailure?>()
        fakes.source.codeExchange = exchange
        val model = VaultsHomeViewModel(fakes.dependencies)
        model.openJoinVault()
        model.checkOwner("at:space/x")
        model.compareCodeInstead()
        model.confirmOwnerWithCode(null)

        exchange.complete(DernFailure.Failed("the codes did not match"))

        val dialog = model.state.value.dialog as VaultDialog.JoinVault
        assertNull(dialog.code)
        assertFalse(dialog.busy)
        assertEquals(0, fakes.source.count("joinVault"))
        assertEquals(
            listOf("the codes did not match"),
            model.effects().filterIsInstance<VaultsEffect.Failure>().map { it.failure.userMessage },
        )
    }

    @Test
    fun cancellingTheCodeStopsTheExchange() {
        val fakes = FakeVaults()
        fakes.source.codeExchange = CompletableDeferred()
        val model = VaultsHomeViewModel(fakes.dependencies)
        model.openJoinVault()
        model.checkOwner("at:space/x")
        model.compareCodeInstead()
        model.confirmOwnerWithCode(null)

        model.cancelOwnerCode()

        val dialog = model.state.value.dialog as VaultDialog.JoinVault
        assertNull(dialog.code)
        assertTrue(fakes.source.codeConfirmed.isEmpty())
        assertEquals(0, fakes.source.count("joinVault"))
    }

    @Test
    fun aJoinWithoutAComparedOwnerDoesNothing() {
        val fakes = FakeVaults()
        val model = VaultsHomeViewModel(fakes.dependencies)
        model.openJoinVault()

        model.confirmJoin()

        assertEquals(0, fakes.source.count("joinVault"))
    }

    @Test
    fun joinErrorsAreReportedAndCloseTheDialog() {
        val fakes = FakeVaults()
        fakes.source.checkFailure = DernFailure.Failed("not a vault reference")
        val model = VaultsHomeViewModel(fakes.dependencies)
        model.openJoinVault()

        model.checkOwner("nonsense")

        assertNull(model.state.value.dialog)
        assertEquals(
            listOf("not a vault reference"),
            model.effects().filterIsInstance<VaultsEffect.Failure>().map { it.failure.userMessage },
        )

        fakes.source.checkFailure = null
        fakes.source.joinFailure = DernFailure.Failed("the owner's key changed")
        model.openJoinVault()
        model.checkOwner("at:space/x")
        model.confirmJoin()

        assertNull(model.state.value.dialog)
        assertEquals(
            listOf("the owner's key changed"),
            model.effects().filterIsInstance<VaultsEffect.Failure>().map { it.failure.userMessage },
        )
    }

    @Test
    fun creatingAVaultKeepsThePersonalChoice() {
        val fakes = FakeVaults()
        var personalSeen: Boolean? = null
        val source = object : VaultsSource by fakes.source {
            override suspend fun createVault(name: String, personal: Boolean) =
                fakes.source.createVault(name, personal).also { personalSeen = personal }
        }
        val model = VaultsHomeViewModel(fakes.dependencies(source))
        model.openCreateVault()

        model.createVault("  Work  ", personal = true)

        assertEquals(true, personalSeen)
        assertNull(model.state.value.dialog)
        assertTrue(model.state.value.vaults.any { it.name == "Work" })
    }

    @Test
    fun syncingTheContactCardCreatesItAndRemembersTheLink() {
        val fakes = FakeVaults(picker = FakeContactPicker(systemContact()))
        val model = VaultsHomeViewModel(fakes.dependencies, now = { 1_700_000_000_000 })

        model.syncContactCard()

        val (vault, itemId, input) = fakes.source.saved.single()
        assertEquals(vault("verified").reference, vault)
        assertNull("a new card", itemId)
        assertEquals(IDENTITY_KIND, input.kind)
        assertEquals(listOf(CONTACT_CARD_TAG), input.tags)
        assertTrue(input.favorite)
        val link = fakes.links.link!!
        assertEquals("new-card", link.itemId)
        assertEquals("Ada Lovelace", link.systemDisplayName)
        assertEquals(1_700_000_000L, link.lastSyncedAt)
    }

    @Test
    fun syncingAnExistingCardMergesIntoIt() {
        val card = searchItem("Me", kind = IDENTITY_KIND, tags = listOf(CONTACT_CARD_TAG), itemId = "card")
        val fakes = FakeVaults(FakeVaultsSource(index = listOf(card)), FakeContactPicker(systemContact()))
        fakes.source.details["card"] = itemDetail(
            academy.rawkode.dern.core.RichItemInput(
                name = "Me",
                kind = IDENTITY_KIND,
                fields = listOf(academy.rawkode.dern.core.ItemField("passport", "123", false)),
                notes = "keep me",
                tags = listOf(CONTACT_CARD_TAG, "family"),
                favorite = true,
                archived = false,
                urls = emptyList(),
                sections = emptyList(),
            ),
            card.vault,
            "card",
        )
        val model = VaultsHomeViewModel(fakes.dependencies)

        model.syncContactCard()

        val (vault, itemId, input) = fakes.source.saved.single()
        assertEquals(card.vault, vault)
        assertEquals("card", itemId)
        assertEquals("keep me", input.notes)
        assertEquals(listOf(CONTACT_CARD_TAG, "family"), input.tags)
        assertTrue(input.fields.any { it.key == "passport" && it.value == "123" })
        assertTrue(input.fields.any { it.key == "email" && it.value == "ada@example.org" })
    }

    @Test
    fun aCancelledContactPickSavesNothing() {
        val fakes = FakeVaults(picker = FakeContactPicker(contact = null))
        val model = VaultsHomeViewModel(fakes.dependencies)

        model.syncContactCard()

        assertEquals(1, fakes.picker.picks)
        assertTrue(fakes.source.saved.isEmpty())
        assertNull(fakes.links.link)
    }

    @Test
    fun anExpiredSignInIsReported() {
        val fakes = FakeVaults()
        val source = object : VaultsSource by fakes.source {
            override fun observeVaults() = flow {
                emit(VaultList(fakes.source.cached, verified = false))
                throw DernFailure.SessionExpired("Sign in again")
            }
        }
        val model = VaultsHomeViewModel(fakes.dependencies(source))

        assertEquals(listOf("cached"), model.state.value.vaults.map { it.name })
        val failure = model.effects().filterIsInstance<VaultsEffect.Failure>().single().failure
        assertTrue(failure is DernFailure.SessionExpired)
    }

    @Test
    fun aFailedCheckIsSaidAndTriedAgainWhenTheHomeComesBack() {
        val fakes = FakeVaults()
        var online = false
        val source = object : VaultsSource by fakes.source {
            override fun observeVaults() = flow {
                emit(VaultList(fakes.source.cached, verified = false))
                if (!online) throw DernFailure.Unreachable()
                emit(VaultList(fakes.source.verified, verified = true))
            }
        }
        val model = VaultsHomeViewModel(fakes.dependencies(source))
        model.onShown()
        assertTrue(model.state.value.unchecked)
        assertFalse(model.state.value.verified)
        assertTrue("the notice says it", model.effects().none { it is VaultsEffect.Failure })

        online = true
        model.onShown()
        assertFalse(model.state.value.unchecked)
        assertTrue(model.state.value.verified)
        assertEquals(listOf("verified"), model.state.value.vaults.map { it.name })
    }
}
