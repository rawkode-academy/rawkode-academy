package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.FieldTier
import academy.rawkode.dern.core.ItemTypeInfo
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.core.UrlBindingEntry
import academy.rawkode.dern.core.VaultSummary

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

    /** A telephone number. */
    Phone,

    /** A port number. */
    Number,
}

/** A variable of an open type such as `#Env`. Its value is a secret, held apart. */
data class EnvVariable(val id: Long, val key: String)

/** A custom field. Its value may be a secret (S16), so it is held apart. */
data class EditorSectionField(val id: Long, val label: String, val kind: String)

/** A custom section and its fields. */
data class EditorSection(val id: Long, val title: String, val fields: List<EditorSectionField>)

/** A file picked for the item, attached once the item is saved. Its bytes are held apart. */
data class EditorFile(val id: Long, val name: String, val sizeBytes: ULong)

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
 * @property vault the vault a save writes to; a new item can still go to
 *   another of [vaults], the ones this account can write to.
 * @property notesShown the notes are on screen: the item has some, or the
 *   user asked for them. [tagsShown] is the same for the tags.
 * @property generated the field Dern filled last and how strong Rust calls
 *   that value. It holds while the field is as Dern left it.
 * @property files the files a save attaches.
 * @property picking the file picker is open.
 * @property attaching the item is saved and its files are being attached.
 * @property generatorOptions the field whose "Generate" options sheet is open.
 * @property sshFingerprint the fingerprint of the keypair just generated.
 */
data class ItemEditorUiState(
    val isNew: Boolean,
    val loading: Boolean = true,
    val unavailable: Boolean = false,
    val vaults: List<VaultSummary> = emptyList(),
    val vault: String = "",
    val types: List<ItemTypeInfo> = emptyList(),
    val kind: String = "",
    val open: Boolean = false,
    val name: String = "",
    val fields: List<EditorField> = emptyList(),
    val envVariables: List<EnvVariable> = emptyList(),
    val tags: String = "",
    val notesShown: Boolean = false,
    val tagsShown: Boolean = false,
    val urls: List<UrlBindingEntry> = emptyList(),
    val sections: List<EditorSection> = emptyList(),
    val files: List<EditorFile> = emptyList(),
    val sshAlgorithm: SshKeyAlgorithm = SshKeyAlgorithm.ED25519,
    val sshComment: String = "",
    val sshFingerprint: String? = null,
    val generated: GeneratedValue? = null,
    val secondaryExpanded: Boolean = false,
    val tertiaryExpanded: Boolean = false,
    val changed: Boolean = false,
    val saving: Boolean = false,
    val generating: Boolean = false,
    val picking: Boolean = false,
    val attaching: Boolean = false,
    val addingUrl: Boolean = false,
    val generatorOptions: GeneratorTarget? = null,
) {
    /** Save is offered: the item has a name and a type, and nothing is in flight. */
    val canSave: Boolean
        get() = !loading && !unavailable && !saving && name.isNotBlank() && kind.isNotEmpty()

    /** The item is an SSH key: the one-step keypair card is shown. */
    val isSshKey: Boolean
        get() = kind == SSH_KEY_KIND

    /** The site a login is for, asked before its name; `null` when it is not among the first fields. */
    val website: EditorField?
        get() = fields.firstOrNull { it.key == WEBSITE_FIELD && it.tier == FieldTier.PRIMARY }
            ?.takeIf { kind == DEFAULT_KIND }

    /** The login can hold a one-time code and has none yet. */
    val canAddTotp: Boolean
        get() = fields.any { it.key == TOTP_FIELD && it.tier != FieldTier.PRIMARY }
}

/** What Dern put in [target] itself, and the [strength] Rust measured. Not the value. */
data class GeneratedValue(val target: GeneratorTarget, val strength: String)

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

/** The field that holds a login's address, the one autofill matches first. */
const val WEBSITE_FIELD = "url"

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
 * A login gets a one-time code only when the user adds one, and a new one
 * ([isNew]) starts from its site.
 */
fun editorFields(
    kind: String,
    type: ItemTypeInfo?,
    extraKeys: List<String>,
    secretKeys: Set<String>,
    isNew: Boolean,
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
            tier = when {
                spec.required || hasValue(spec.key) -> FieldTier.PRIMARY
                isNew && kind == DEFAULT_KIND && spec.key == WEBSITE_FIELD -> FieldTier.PRIMARY
                kind == DEFAULT_KIND && spec.key == TOTP_FIELD -> FieldTier.SECONDARY
                else -> spec.tier
            },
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
    "phone", "telephone", "branchphone" -> EditorInput.Phone
    "username", "user", "database", "adminusername", "ssid", "swiftbic", "publickey", "network" -> EditorInput.Technical
    else -> EditorInput.Text
}

/** Tags typed as "prod, infra, 2fa". */
fun parseTags(text: String): List<String> = text.split(',').map { it.trim() }.filter { it.isNotEmpty() }

/**
 * [address] as autofill can match it: "example.com" gets its `https://`.
 * Anything that names a scheme, or is no host name, stays as typed.
 */
internal fun webAddress(address: String): String {
    val trimmed = address.trim()
    val host = trimmed.takeWhile { it != '/' && it != '?' && it != '#' }
    return if ("://" in trimmed || '.' !in host || host.any { it.isWhitespace() }) trimmed else "https://$trimmed"
}

/**
 * A name for a login to [address]: "Example" for `https://www.example.com`.
 * Only a suggestion, which the user can type over. `null` while [address]
 * names no site.
 */
internal fun suggestedName(address: String): String? {
    val host = siteName(listOf(webAddress(address)))?.substringBefore(':') ?: return null
    val labels = host.split('.')
    if (labels.size < 2 || labels.any { it.isEmpty() }) return null
    // An address of numbers has no name in it.
    if (labels.all { label -> label.all(Char::isDigit) }) return host
    // "example.co.uk": a short label before a country is part of the ending.
    val ending = if (labels.size > 2 && labels.last().length == 2 && labels[labels.size - 2].length <= 3) 2 else 1
    return labels[labels.size - ending - 1].replaceFirstChar { it.uppercase() }
}
