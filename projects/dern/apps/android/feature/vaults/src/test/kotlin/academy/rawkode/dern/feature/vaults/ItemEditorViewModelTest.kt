package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.CustomFieldEntry
import academy.rawkode.dern.core.CustomSectionEntry
import academy.rawkode.dern.core.FieldSpec
import academy.rawkode.dern.core.FieldTier
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.ItemTypeInfo
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.core.UrlBindingEntry
import academy.rawkode.dern.data.BoundedBytes
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.edited
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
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
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * The item editor's ViewModel: secrecy from Rust, secrets held only in
 * secret field states, "Generate" and the one-step SSH keypair in Rust,
 * a save queued through the source once, and everything wiped on save and
 * on a lock.
 */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ItemEditorViewModelTest {
    @Before
    fun setUp() {
        Dispatchers.setMain(UnconfinedTestDispatcher())
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun editor(fakes: FakeItemEditor = FakeItemEditor(), itemId: String? = "forge") =
        ItemEditorViewModel(fakes.dependencies, VAULT, itemId).also { it.load() }

    private fun ItemEditorViewModel.field(key: String) = state.value.fields.single { it.key == key }

    private fun ItemEditorViewModel.secretText(slot: SecretSlot) = secret(slot).read().use { String(it) }

    private fun ItemEditorViewModel.effects(): MutableList<ItemEditorEffect> {
        val seen = mutableListOf<ItemEditorEffect>()
        CoroutineScope(Dispatchers.Main).launch { effect.collect { seen += it } }
        return seen
    }

    @Test
    fun aNewItemStartsAsALoginWithRustDecidingWhichFieldsAreSecret() {
        val model = editor(itemId = null)

        val state = model.state.value
        assertTrue(state.isNew)
        assertEquals("#Login", state.kind)
        assertFalse(model.field("username").secret)
        assertTrue(model.field("password").secret)
        // The type calls it public, Rust's rule does not: it is typed as a secret.
        assertTrue(model.field("recoveryEmail").secret)
        assertEquals(FieldTier.SECONDARY, model.field("totp").tier)
        assertEquals("the site comes first", "url", state.website?.key)
        assertFalse("nothing changed yet", model.hasUnsavedChanges)
        assertFalse(state.canSave)
    }

    @Test
    fun anExistingItemsSecretsLiveOnlyInSecretFieldStates() {
        val model = editor()

        val state = model.state.value
        assertEquals("Forge", state.name)
        assertEquals("alice", model.field("username").value)
        assertEquals("", model.field("password").value)
        assertEquals(PASSWORD, model.secretText(SecretSlot.Field("password")))
        assertEquals(NOTES, model.secretText(SecretSlot.Notes))
        val recovery = state.sections.single().fields.first()
        assertEquals(RECOVERY_CODE, model.secretText(SecretSlot.SectionValue(recovery.id)))
        assertEquals("a stored optional field is shown with the primary ones", FieldTier.PRIMARY, model.field("totp").tier)
        for (secret in listOf(PASSWORD, NOTES, RECOVERY_CODE, TOTP_SECRET)) {
            assertFalse("the UI state never holds $secret", state.toString().contains(secret))
        }
        assertEquals("work", state.tags)
        assertFalse(model.hasUnsavedChanges)
    }

    @Test
    fun aSaveQueuesTheWholeItemOnceAndWipesEverySecret() {
        val fakes = FakeItemEditor(source = FakeItemEditorSource(item = loginDetail(favorite = true)))
        val model = editor(fakes)
        val effects = model.effects()
        val password = model.secret(SecretSlot.Field("password"))

        model.setName("Forge (work)")
        model.setTags("work, git")
        model.addUrl("androidapp://example.forge", "exact")
        assertTrue(model.hasUnsavedChanges)
        model.save()

        val (vault, edited, input) = fakes.source.saves.single()
        assertEquals(VAULT, vault)
        // Rust refuses the save if the item is no longer at this version.
        assertEquals(loginDetail(favorite = true).edited(), edited)
        assertEquals("Forge (work)", input.name)
        assertEquals("#Login", input.kind)
        assertEquals(
            listOf(
                ItemField("username", "alice", false),
                ItemField("password", PASSWORD, false),
                ItemField("totp", TOTP_SECRET, false),
                ItemField("recoveryEmail", "alice@backup.example", false),
            ),
            input.fields,
        )
        assertEquals(NOTES, input.notes)
        assertEquals(listOf("work", "git"), input.tags)
        assertTrue("a favourite stays one", input.favorite)
        assertEquals(
            listOf(
                UrlBindingEntry("https://forge.example", "domain", null),
                UrlBindingEntry("androidapp://example.forge", "exact", null),
            ),
            input.urls,
        )
        assertEquals(
            listOf(
                CustomSectionEntry(
                    "Extra",
                    listOf(
                        CustomFieldEntry("Recovery code", RECOVERY_CODE, "concealed"),
                        CustomFieldEntry("Backup authenticator", TOTP_SECRET, "totp"),
                    ),
                ),
            ),
            input.sections,
        )
        assertEquals(listOf(ItemEditorEffect.Saved(ItemEditorViewModel.savedNotice("Forge (work)"))), effects)
        assertTrue("the secrets are wiped", password.read().isEmpty)
        assertFalse(model.hasUnsavedChanges)
    }

    @Test
    fun aNewItemIsSavedWithoutAnIdentifier() {
        val fakes = FakeItemEditor()
        val model = editor(fakes, itemId = null)
        model.setName("Mail")
        model.setFieldValue("username", "bob")
        model.secret(SecretSlot.Field("password")).replace("pw")

        model.save()

        val (_, edited, input) = fakes.source.saves.single()
        assertNull(edited)
        assertEquals(listOf(ItemField("username", "bob", false), ItemField("password", "pw", false)), input.fields)
        assertNull(input.notes)
    }

    @Test
    fun aFailedSaveKeepsTheEditorAndItsValues() {
        val fakes = FakeItemEditor()
        fakes.source.saveFailure = DernFailure.Failed("password: does not match")
        val model = editor(fakes)
        val effects = model.effects()
        model.setName("Forge 2")

        model.save()

        assertEquals(listOf(ItemEditorEffect.Failure(fakes.source.saveFailure!!)), effects)
        assertFalse(model.state.value.saving)
        assertEquals(PASSWORD, model.secretText(SecretSlot.Field("password")))
        assertTrue(model.hasUnsavedChanges)
    }

    @Test
    fun generateFillsTheFieldInRustWithTheFirstUrlAsItsLabel() {
        val fakes = FakeItemEditor()
        val model = editor(fakes)

        model.generate(GeneratorTarget.Field("password"))

        assertEquals(listOf(FieldGeneration.PasswordOrPassphrase to "https://forge.example"), fakes.generator.generations)
        assertEquals(GENERATED_PASSWORD, model.secretText(SecretSlot.Field("password")))
        assertTrue(model.hasUnsavedChanges)
        assertFalse(model.state.value.toString().contains(GENERATED_PASSWORD))
    }

    @Test
    fun theOptionsSheetGeneratesTheChosenKind() {
        val fakes = FakeItemEditor()
        val model = editor(fakes)

        model.openGeneratorOptions(GeneratorTarget.Field("password"))
        assertEquals(GeneratorTarget.Field("password"), model.state.value.generatorOptions)
        model.generateWith(FieldGenerator.Pin)

        assertNull(model.state.value.generatorOptions)
        assertEquals(FieldGeneration.Of(FieldGenerator.Pin), fakes.generator.generations.single().first)
        assertEquals(GENERATED_PIN, model.secretText(SecretSlot.Field("password")))
    }

    @Test
    fun aFieldThatIsGivenNotChosenOffersNoGenerate() {
        val model = editor()

        assertNull(model.field("totp").generation)
        assertNull(model.field("username").generation)
        assertEquals(FieldGeneration.PasswordOrPassphrase, model.field("password").generation)
    }

    @Test
    fun theSshKeypairIsGeneratedInOneStepWithTheSavedPostQuantumAlgorithm() {
        val fakes = FakeItemEditor(source = FakeItemEditorSource(item = null))
        val model = editor(fakes, itemId = null)
        model.selectKind(SSH_KEY_KIND)
        assertTrue(model.state.value.isSshKey)
        assertEquals(SshKeyAlgorithm.MLDSA44_ED25519, model.state.value.sshAlgorithm)
        assertEquals("alice@phone", model.state.value.sshComment)
        assertEquals(FieldGeneration.SshKeypair, model.field(PRIVATE_KEY_FIELD).generation)

        model.generateSshKeypair()

        assertEquals(listOf(SshKeyAlgorithm.MLDSA44_ED25519 to "alice@phone"), fakes.generator.keypairs)
        assertEquals(PRIVATE_KEY, model.secretText(SecretSlot.Field(PRIVATE_KEY_FIELD)))
        // publicKey is not on Rust's descriptive list: it is held as a secret too.
        assertTrue(model.field(PUBLIC_KEY_FIELD).secret)
        assertEquals(MLDSA_PUBLIC_KEY, model.secretText(SecretSlot.Field(PUBLIC_KEY_FIELD)))
        assertEquals("SHA256:fingerprint", model.state.value.sshFingerprint)

        model.setName("phone key")
        model.save()
        val fields = fakes.source.saves.single().third.fields
        assertEquals(
            listOf(ItemField(PRIVATE_KEY_FIELD, PRIVATE_KEY, false), ItemField(PUBLIC_KEY_FIELD, MLDSA_PUBLIC_KEY, false)),
            fields,
        )
    }

    @Test
    fun theSshCardCanAskForAnEd25519KeyInstead() {
        val fakes = FakeItemEditor(source = FakeItemEditorSource(item = null))
        val model = editor(fakes, itemId = null)
        model.selectKind(SSH_KEY_KIND)
        model.setSshAlgorithm(SshKeyAlgorithm.ED25519)
        model.setSshComment(" bob@laptop ")

        model.generate(GeneratorTarget.Field(PRIVATE_KEY_FIELD))

        assertEquals(listOf(SshKeyAlgorithm.ED25519 to "bob@laptop"), fakes.generator.keypairs)
        assertEquals(ED25519_PUBLIC_KEY, model.secretText(SecretSlot.Field(PUBLIC_KEY_FIELD)))
    }

    @Test
    fun changingTheTypeKeepsTheValuesBothTypesHave() {
        val model = editor(FakeItemEditor(source = FakeItemEditorSource(item = null)), itemId = null)
        model.setFieldValue("username", "alice")
        val password = model.secret(SecretSlot.Field("password"))
        password.replace("pw")

        model.selectKind("#Server")

        assertEquals(listOf("host", "pin"), model.state.value.fields.map { it.key })
        assertTrue("the password went with its type, wiped", password.read().isEmpty)
        assertEquals(FieldGeneration.Of(FieldGenerator.Pin), model.field("pin").generation)
    }

    @Test
    fun anEnvItemIsEditedAsVariablesWhoseValuesAreSecrets() {
        val fakes = FakeItemEditor(source = FakeItemEditorSource(item = envDetail()))
        val model = editor(fakes)

        val state = model.state.value
        assertTrue(state.open)
        assertTrue(state.fields.isEmpty())
        val variable = state.envVariables.single()
        assertEquals("API_TOKEN", variable.key)
        assertEquals(ENV_SECRET, model.secretText(SecretSlot.EnvValue(variable.id)))

        model.addEnvVariable()
        val added = model.state.value.envVariables.last()
        model.setEnvKey(added.id, "DATABASE_URL")
        model.generate(GeneratorTarget.EnvValue(added.id))
        model.save()

        assertEquals(
            listOf(ItemField("API_TOKEN", ENV_SECRET, false), ItemField("DATABASE_URL", GENERATED_PASSWORD, false)),
            fakes.source.saves.single().third.fields,
        )
    }

    @Test
    fun customSectionsKeepTypedFieldsAndDropEmptyOnes() {
        val fakes = FakeItemEditor(source = FakeItemEditorSource(item = null))
        val model = editor(fakes, itemId = null)
        model.setName("Bank")
        model.addSection()
        val section = model.state.value.sections.single()
        val field = section.fields.single()
        model.setSectionTitle(section.id, "Recovery")
        model.setSectionFieldLabel(section.id, field.id, "Code")
        model.setSectionFieldKind(section.id, field.id, "concealed")
        model.secret(SecretSlot.SectionValue(field.id)).replace("1234-5678")
        model.addSectionField(section.id)

        model.save()

        assertEquals(
            listOf(CustomSectionEntry("Recovery", listOf(CustomFieldEntry("Code", "1234-5678", "concealed")))),
            fakes.source.saves.single().third.sections,
        )
    }

    @Test
    fun aCustomValueWithNoTitleReachesRustWhichRefusesIt() {
        val fakes = FakeItemEditor(source = FakeItemEditorSource(item = null))
        val model = editor(fakes, itemId = null)
        model.setName("Bank")
        model.addSection()
        val section = model.state.value.sections.single()
        val field = section.fields.single()
        model.setSectionTitle(section.id, "")
        model.setSectionFieldLabel(section.id, field.id, "Code")
        model.secret(SecretSlot.SectionValue(field.id)).replace("1234-5678")

        model.save()

        assertEquals(
            listOf(CustomSectionEntry("", listOf(CustomFieldEntry("Code", "1234-5678", "text")))),
            fakes.source.saves.single().third.sections,
        )
    }

    @Test
    fun theUrlDialogTakesAppUrisAndOnlyKnownMatchModes() {
        val model = editor(FakeItemEditor(source = FakeItemEditorSource(item = null)), itemId = null)

        model.openAddUrl()
        assertTrue(model.state.value.addingUrl)
        model.addUrl("  androidapp://com.example.app ", "startsWith")
        model.addUrl("https://example.com", "anything")

        assertFalse(model.state.value.addingUrl)
        assertEquals(listOf(UrlBindingEntry("androidapp://com.example.app", "startsWith", null)), model.state.value.urls)
    }

    @Test
    fun aLockWipesEverySecretAndALateSaveIsIgnored() {
        val fakes = FakeItemEditor()
        val gate = CompletableDeferred<Unit>()
        fakes.source.saveGate = gate
        val model = editor(fakes)
        val password = model.secret(SecretSlot.Field("password"))
        val effects = model.effects()
        model.setName("Forge 2")
        model.save()

        fakes.lockEpoch.value = 1
        gate.complete(Unit)

        assertTrue(password.read().isEmpty)
        assertTrue(model.state.value.unavailable)
        assertTrue(model.state.value.fields.isEmpty())
        assertTrue("nothing reported after the lock", effects.isEmpty())
        model.setName("after the lock")
        assertEquals("", model.state.value.name)
    }

    @Test
    fun aDiscardWipesWhatWasTyped() {
        val model = editor()
        val password = model.secret(SecretSlot.Field("password"))
        model.setName("changed")

        model.discard()

        assertTrue(password.read().isEmpty)
        assertFalse(model.hasUnsavedChanges)
    }

    @Test
    fun anItemThatCannotBeReadIsUnavailable() {
        val fakes = FakeItemEditor(source = FakeItemEditorSource(item = null))
        val model = editor(fakes)

        assertTrue(model.state.value.unavailable)
        assertFalse(model.state.value.canSave)
    }

    @Test
    fun aNewLoginIsOfferedAPasswordThatIsNoChangeAndNotInTheHistory() {
        val fakes = FakeItemEditor()
        val model = editor(fakes, itemId = null)

        assertEquals(OFFERED_PASSWORD, model.secretText(SecretSlot.Field("password")))
        assertEquals(GeneratedValue(GeneratorTarget.Field("password"), "strong"), model.state.value.generated)
        assertEquals(listOf<FieldGeneration>(FieldGeneration.PasswordOrPassphrase), fakes.generator.offers)
        assertTrue("nothing recorded", fakes.generator.generations.isEmpty())
        assertFalse(model.hasUnsavedChanges)
    }

    @Test
    fun anExistingLoginIsNeverOfferedAPassword() {
        val fakes = FakeItemEditor(source = FakeItemEditorSource(item = loginDetail(fields = emptyList())))
        val model = editor(fakes)

        assertTrue(model.secret(SecretSlot.Field("password")).isEmpty)
        assertTrue(fakes.generator.offers.isEmpty())
    }

    @Test
    fun anOfferedPasswordDoesNotFollowTheItemToAnotherType() {
        val database = ItemTypeInfo(
            kind = "#Database",
            description = "A database",
            fields = listOf(FieldSpec("password", true, true, false, null, FieldTier.PRIMARY)),
            open = false,
        )
        val model = editor(FakeItemEditor(source = FakeItemEditorSource(types = EDITOR_TYPES + database)), itemId = null)

        model.selectKind("#Database")
        assertTrue("a password nobody asked for", model.secret(SecretSlot.Field("password")).isEmpty)
        assertNull(model.state.value.generated)

        model.selectKind("#Login")
        assertEquals(OFFERED_PASSWORD, model.secretText(SecretSlot.Field("password")))
    }

    @Test
    fun theSiteNamesTheLoginUntilTheUserDoesAndIsSavedWithItsScheme() {
        val fakes = FakeItemEditor()
        val model = editor(fakes, itemId = null)

        model.setFieldValue("url", "www.juniper.example")
        assertEquals("Juniper", model.state.value.name)
        model.setName("Garden")
        model.setFieldValue("url", "larch.example/login")
        assertEquals("Garden", model.state.value.name)
        model.save()

        val fields = fakes.source.saves.single().third.fields
        assertTrue(ItemField("url", "https://larch.example/login", false) in fields)
    }

    @Test
    fun aNameIsSuggestedOnlyFromASite() {
        assertEquals("Example", suggestedName("https://accounts.example.com/login"))
        assertEquals("Example", suggestedName("example.co.uk"))
        assertEquals("192.168.0.1", suggestedName("http://192.168.0.1:8080"))
        assertNull(suggestedName("exam"))
        assertNull(suggestedName("example."))
        assertNull(suggestedName("androidapp://com.example"))
        assertEquals("androidapp://com.example", webAddress(" androidapp://com.example "))
        assertEquals("not a site.", webAddress("not a site."))
    }

    @Test
    fun movingANewItemToAnotherVaultTakesThatVaultsTypesAndKeepsWhatWasTyped() {
        val fakes = FakeItemEditor()
        val work = vault("work").reference
        fakes.source.typesOf[work] = EDITOR_TYPES.filter { it.kind == "#Login" }
        val model = editor(fakes, itemId = null)
        model.setName("Mail")
        model.setFieldValue("username", "bob")

        model.selectVault("at:space/did:plc:other/academy.rawkode.dern.vault/unknown")
        assertEquals("only a vault it can write to", VAULT, model.state.value.vault)
        model.selectVault(work)
        model.save()

        assertEquals(listOf("#Login"), model.state.value.types.map { it.kind })
        val (vault, _, input) = fakes.source.saves.single()
        assertEquals(work, vault)
        assertEquals("Mail", input.name)
        assertEquals(
            listOf(ItemField("username", "bob", false), ItemField("password", OFFERED_PASSWORD, false)),
            input.fields,
        )
    }

    @Test
    fun aPasswordFromTheGeneratorStartsTheLoginInTheFirstVault() {
        val fakes = FakeItemEditor()
        val handed = PasswordForLogin(SecretInput.adopt("from-the-generator".toCharArray()), "good")
        val model = ItemEditorViewModel(fakes.dependencies, vault = null, itemId = null, handed)
        model.load()

        assertEquals(vault("personal").reference, model.state.value.vault)
        assertEquals("from-the-generator", model.secretText(SecretSlot.Field("password")))
        assertEquals("good", model.state.value.generated?.strength)
        assertTrue(handed.value.isWiped)
        assertTrue("the user chose it, so leaving asks", model.hasUnsavedChanges)
        assertTrue(fakes.generator.offers.isEmpty())
    }

    // ── Files ──────────────────────────────────────────────

    private fun FakeItemEditor.pick(model: ItemEditorViewModel, name: String, contents: String = name): ByteArray {
        val bytes = contents.toByteArray()
        documents.opened = BoundedBytes(name, bytes)
        model.pickFile()
        return bytes
    }

    @Test
    fun aFilePickedForANewItemIsAttachedOnceTheItemIsPublished() {
        val fakes = FakeItemEditor()
        val model = editor(fakes, itemId = null)
        val effects = model.effects()
        model.setName("Juniper")
        val bytes = fakes.pick(model, "codes.txt", "one two")
        assertEquals("codes.txt", model.state.value.files.single().name)
        assertTrue("nothing is sent before the save", fakes.source.attached.isEmpty())

        model.save()

        assertEquals(listOf("save", "publish write", "attach new-item"), fakes.source.calls.takeLast(3))
        assertEquals(listOf("codes.txt" to "one two"), fakes.source.attached)
        assertTrue("the bytes are wiped", bytes.all { it == 0.toByte() })
        assertEquals(ItemEditorEffect.Saved(ItemEditorViewModel.attachedNotice("Juniper", 1)), effects.single())
        assertFalse(model.hasUnsavedChanges)
    }

    @Test
    fun offlineTheItemIsKeptAndTheUserIsToldTheFileIsNotOnIt() {
        val fakes = FakeItemEditor()
        fakes.source.publishes = false
        val model = editor(fakes, itemId = null)
        val effects = model.effects()
        model.setName("Juniper")
        val bytes = fakes.pick(model, "codes.txt")

        model.save()

        assertEquals(1, fakes.source.saves.size)
        assertTrue(fakes.source.attached.isEmpty())
        assertTrue(bytes.all { it == 0.toByte() })
        assertEquals(
            ItemEditorEffect.Saved("Saved “Juniper”, but “codes.txt” was not attached. The item has not synced yet. Add it from the item."),
            effects.single(),
        )
    }

    @Test
    fun aRefusedFileIsNamedAndTheOthersAreAttached() {
        val fakes = FakeItemEditor()
        fakes.source.refused += "bad.bin"
        val model = editor(fakes)
        val effects = model.effects()
        fakes.pick(model, "bad.bin")
        fakes.pick(model, "good.txt")

        model.save()

        assertEquals(listOf("good.txt"), fakes.source.attached.map { it.first })
        assertEquals(
            ItemEditorEffect.Saved("Saved “Forge”, but “bad.bin” was not attached. The file was refused. Add it from the item."),
            effects.single(),
        )
    }

    @Test
    fun aRemovedFileAndALockWipeTheBytes() {
        val fakes = FakeItemEditor()
        val model = editor(fakes)
        val removed = fakes.pick(model, "a.txt")
        val held = fakes.pick(model, "b.txt")

        model.removeFile(model.state.value.files.first().id)
        assertTrue(removed.all { it == 0.toByte() })
        assertEquals(listOf("b.txt"), model.state.value.files.map { it.name })

        fakes.lockEpoch.value++
        assertTrue(held.all { it == 0.toByte() })
        assertTrue(model.state.value.files.isEmpty())
    }

    @Test
    fun stoppingWhileFilesAreAttachedLeavesTheRestOut() {
        val fakes = FakeItemEditor()
        val gate = CompletableDeferred<Unit>()
        fakes.source.attachGate = gate
        val model = editor(fakes)
        fakes.pick(model, "a.txt")
        fakes.pick(model, "b.txt")

        model.save()
        assertTrue(model.state.value.attaching)
        assertTrue("leaving asks first", model.hasUnsavedChanges)
        model.discard()
        gate.complete(Unit)

        assertFalse("a wiped file is never sent", fakes.source.attached.any { it.first == "b.txt" })
    }
}
