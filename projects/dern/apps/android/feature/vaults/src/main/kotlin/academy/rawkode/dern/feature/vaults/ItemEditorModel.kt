package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.FieldTier
import academy.rawkode.dern.core.ItemTypeInfo
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.core.UrlBindingEntry

/**
 * A field the editor shows: one the item's type declares, or one the item
 * already holds. It never carries a secret's value: [secret] fields keep
 * theirs in a [academy.rawkode.dern.ui.text.SecretFieldState].
 *
 * @property secret Rust calls it secret (S16): it is typed into a
 *   `SecretTextField`, whose keyboard neither suggests nor learns.
 * @property tier the group it is shown in: secondary and tertiary fields
 *   are collapsed until asked for.
 * @property generation what "Generate" makes for it, or `null` when the
 *   field is not generated.
 * @property value the value of a field that is not secret.
 */
data class EditorField(
    val key: String,
    val required: Boolean,
    val secret: Boolean,
    val multiline: Boolean,
    val hint: String?,
    val tier: FieldTier,
    val generation: FieldGeneration?,
    val value: String = "",
) {
    /** The label shown, "Admin password" for `adminPassword`. */
    val label: String
        get() = fieldLabel(key) + if (required) " *" else ""

    /** How a field that is not secret is typed. */
    val input: EditorInput
        get() = inputFor(key)
}

/** How a field that is not secret is typed: the keyboard it gets. */
enum class EditorInput {
    /** Ordinary words, such as a card holder's name. */
    Text,

    /** A web address or host. */
    Url,

    /** An email address. */
    Email,

    /** An identifier such as a user name: no autocorrect, no capitals. */
    Technical,

    /** A port number. */
    Number,
}

/** A variable of an open type such as `#Env`. Its value is a secret, held apart. */
data class EnvVariable(val id: Long, val key: String)

/** A custom field. Its value is a secret (S16), held apart. */
data class EditorSectionField(val id: Long, val label: String, val kind: String)

/** A custom section and its fields. */
data class EditorSection(val id: Long, val title: String, val fields: List<EditorSectionField>)

/** Where a secret the editor holds lives. */
sealed interface SecretSlot {
    /** A secret field of the item's type. */
    data class Field(val key: String) : SecretSlot

    /** The notes. */
    data object Notes : SecretSlot

    /** The value of an `#Env` variable. */
    data class EnvValue(val id: Long) : SecretSlot

    /** The value of a custom field. */
    data class SectionValue(val id: Long) : SecretSlot
}

/** A field "Generate" fills. */
sealed interface GeneratorTarget {
    /** A field of the item's type. */
    data class Field(val key: String) : GeneratorTarget

    /** The value of an `#Env` variable. */
    data class EnvValue(val id: Long) : GeneratorTarget
}

/**
 * The item editor. It holds no secret: secret values live in the
 * ViewModel's secret field states, dropped on save, on a lock and when the
 * editor is cleared.
 *
 * @property isNew the editor creates an item; only then can its type change.
 * @property open the type takes any field: the `#Env` variables editor.
 * @property changed the user changed something other than a secret's text
 *   (those count through their states).
 * @property generatorOptions the field whose "Generate" options sheet is open.
 * @property sshFingerprint the fingerprint of the keypair just generated.
 */
data class ItemEditorUiState(
    val isNew: Boolean,
    val loading: Boolean = true,
    val unavailable: Boolean = false,
    val types: List<ItemTypeInfo> = emptyList(),
    val kind: String = "",
    val open: Boolean = false,
    val name: String = "",
    val fields: List<EditorField> = emptyList(),
    val envVariables: List<EnvVariable> = emptyList(),
    val tags: String = "",
    val favorite: Boolean = false,
    val archived: Boolean = false,
    val urls: List<UrlBindingEntry> = emptyList(),
    val sections: List<EditorSection> = emptyList(),
    val sshAlgorithm: SshKeyAlgorithm = SshKeyAlgorithm.ED25519,
    val sshComment: String = "",
    val sshFingerprint: String? = null,
    val secondaryExpanded: Boolean = false,
    val tertiaryExpanded: Boolean = false,
    val changed: Boolean = false,
    val saving: Boolean = false,
    val generating: Boolean = false,
    val addingUrl: Boolean = false,
    val generatorOptions: GeneratorTarget? = null,
) {
    /** Save is offered: the item has a name and a type, and nothing is in flight. */
    val canSave: Boolean
        get() = !loading && !unavailable && !saving && name.isNotBlank() && kind.isNotEmpty()

    /** The item is an SSH key: the one-step keypair card is shown. */
    val isSshKey: Boolean
        get() = kind == SSH_KEY_KIND
}

/** The URL match modes Rust's autofill knows, in the order the dialog offers them. */
val URL_MATCH_MODES = listOf("domain", "host", "exact", "startsWith", "never")

/** The kinds a custom field can have, in the order the editor offers them. */
val CUSTOM_FIELD_KINDS = listOf(
    "text", "concealed", "totp", "url", "email", "phone", "date", "monthYear", "address", "reference",
)

/** The type of an SSH key item. */
const val SSH_KEY_KIND = "#SshKey"

/** The `#SshKey` field that holds the private key. */
const val PRIVATE_KEY_FIELD = "privateKey"

/** The `#SshKey` field that holds the public key line. */
const val PUBLIC_KEY_FIELD = "publicKey"

/** The type a new item starts as, when the vault defines it. */
const val DEFAULT_KIND = "#Login"

/** The SSH key comment when the generator saved none. */
const val DEFAULT_SSH_COMMENT = "user@dern"

// Fields never generated, though secret: they are given, not chosen.
private val NotGenerated = setOf("number", "cvc", "totp", "accountNumber", "iban", "seedPhrase")

// Fields generated though a type may not mark them secret.
private val AlwaysGenerated = setOf(
    "password", "adminPassword", "passphrase", "value", "key", "secret", "pin", "privateKey", "sshKey", "licenseKey",
)

/**
 * What "Generate" makes for [key] of an item of [kind], as the Flutter
 * editor did: PINs for `pin`, API tokens for API keys, an SSH keypair for
 * an SSH private key, the saved default for `#Secret.value`, otherwise a
 * password or passphrase. `null` when the field is not generated.
 */
fun fieldGeneration(kind: String, key: String, secret: Boolean): FieldGeneration? {
    if (key in NotGenerated || !(secret || key in AlwaysGenerated)) return null
    return when {
        key == "pin" -> FieldGeneration.Of(FieldGenerator.Pin)
        (key == "key" || key == "secret") && kind == "#ApiKey" -> FieldGeneration.Of(FieldGenerator.ApiToken)
        key == "sshKey" -> FieldGeneration.SshKeypair
        key == PRIVATE_KEY_FIELD && kind == SSH_KEY_KIND -> FieldGeneration.SshKeypair
        key == PRIVATE_KEY_FIELD -> FieldGeneration.Of(FieldGenerator.ApiToken)
        key == "value" && kind == "#Secret" -> FieldGeneration.SavedDefault
        else -> FieldGeneration.PasswordOrPassphrase
    }
}

/**
 * The editor's fields for an item of [kind]: [type]'s fields in its order,
 * then any other field the item holds ([extraKeys]). A field is secret
 * when the type marks it or Rust's rules say so ([secretKeys]). An
 * optional field that already holds a value is shown with the primary ones.
 */
fun editorFields(
    kind: String,
    type: ItemTypeInfo?,
    extraKeys: List<String>,
    secretKeys: Set<String>,
    hasValue: (String) -> Boolean,
): List<EditorField> {
    val declared = type?.fields.orEmpty().map { spec ->
        val secret = spec.secret || spec.key in secretKeys
        EditorField(
            key = spec.key,
            required = spec.required,
            secret = secret,
            multiline = spec.multiline,
            hint = spec.hint,
            tier = if (spec.required || hasValue(spec.key)) FieldTier.PRIMARY else spec.tier,
            generation = fieldGeneration(kind, spec.key, secret),
        )
    }
    val declaredKeys = declared.mapTo(HashSet()) { it.key }
    val extra = extraKeys.filter { it !in declaredKeys }.distinct().map { key ->
        val secret = key in secretKeys
        EditorField(
            key = key,
            required = false,
            secret = secret,
            multiline = false,
            hint = null,
            tier = FieldTier.PRIMARY,
            generation = fieldGeneration(kind, key, secret),
        )
    }
    return declared + extra
}

/** "Admin password" for `adminPassword`, "Url" for `url`. */
fun fieldLabel(key: String): String {
    val words = key.replace(Regex("([a-z0-9])([A-Z])"), "$1 $2").replace('_', ' ').trim()
    return words.lowercase().replaceFirstChar { it.uppercase() }
}

/** "Month and year" for `monthYear`. */
fun customKindLabel(kind: String): String = when (kind) {
    "totp" -> "One-time password"
    "monthYear" -> "Month and year"
    "url" -> "URL"
    else -> fieldLabel(kind)
}

/** The keyboard of a field that is not secret, by what it holds. */
internal fun inputFor(key: String): EditorInput = when (key.lowercase()) {
    "url", "website", "adminurl", "host", "hostname", "rpid" -> EditorInput.Url
    "email" -> EditorInput.Email
    "port" -> EditorInput.Number
    "username", "user", "database" -> EditorInput.Technical
    else -> EditorInput.Text
}

/** Tags typed as "prod, infra, 2fa". */
fun parseTags(text: String): List<String> = text.split(',').map { it.trim() }.filter { it.isNotEmpty() }
