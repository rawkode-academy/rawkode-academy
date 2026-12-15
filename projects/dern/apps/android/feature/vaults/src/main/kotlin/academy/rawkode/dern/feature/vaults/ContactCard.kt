package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.SearchItemSummary
import academy.rawkode.dern.core.UrlBindingEntry
import academy.rawkode.dern.data.PreferencesStore
import academy.rawkode.dern.data.SystemContact
import org.json.JSONException
import org.json.JSONObject
import java.util.Locale

/** The item type of a contact card. */
const val IDENTITY_KIND = "#Identity"

/** The tag that marks an `#Identity` item as the contact card. */
const val CONTACT_CARD_TAG = "contact-card"

/**
 * The non-secret pointer from this device's system contact to the Dern
 * `#Identity` item that is the user's contact card. Stored in the
 * appearance preferences under the Flutter build's key and JSON shape, so
 * the link survives the upgrade. It names the item, never a field value.
 */
data class ContactCardLink(
    val vault: String,
    val itemId: String,
    val systemContactUri: String? = null,
    val systemLookupKey: String? = null,
    val systemDisplayName: String? = null,
    val lastSyncedAt: Long? = null,
) {
    /** The JSON document the Flutter build stored. */
    fun toJson(): String = JSONObject().apply {
        put("vault", vault)
        put("itemId", itemId)
        systemContactUri?.let { put("systemContactUri", it) }
        systemLookupKey?.let { put("systemLookupKey", it) }
        systemDisplayName?.let { put("systemDisplayName", it) }
        lastSyncedAt?.let { put("lastSyncedAt", it) }
    }.toString()

    companion object {
        /** Reads a stored link; `null` when there is none or it is unusable. */
        fun fromJson(json: String?): ContactCardLink? {
            if (json.isNullOrBlank()) return null
            return try {
                val document = JSONObject(json)
                val vault = document.optString("vault").trim()
                val itemId = document.optString("itemId").trim()
                if (vault.isEmpty() || itemId.isEmpty()) return null
                ContactCardLink(
                    vault = vault,
                    itemId = itemId,
                    systemContactUri = document.optionalString("systemContactUri"),
                    systemLookupKey = document.optionalString("systemLookupKey"),
                    systemDisplayName = document.optionalString("systemDisplayName"),
                    lastSyncedAt = if (document.has("lastSyncedAt")) document.optLong("lastSyncedAt") else null,
                )
            } catch (_: JSONException) {
                null
            }
        }

        private fun JSONObject.optionalString(key: String): String? =
            if (has(key) && !isNull(key)) optString(key) else null
    }
}

/** Where the contact card link is kept. */
interface ContactCardLinkStore {
    /** The stored link, or `null`. */
    fun load(): ContactCardLink?

    /** Stores [link]. */
    fun save(link: ContactCardLink)
}

/** [ContactCardLinkStore] over the app's preferences (`contactCardPrefsJson`). */
class PreferencesContactCardLinkStore(private val preferences: PreferencesStore) : ContactCardLinkStore {
    override fun load(): ContactCardLink? = ContactCardLink.fromJson(preferences.contactCardPreferencesJson())

    override fun save(link: ContactCardLink) {
        preferences.saveContactCardPreferencesJson(link.toJson())
    }
}

/** Finds the contact card and turns a system contact into one. */
object ContactCards {
    /**
     * The contact card among the [index]'s active items: the linked item,
     * else an `#Identity` item tagged [CONTACT_CARD_TAG], else one named
     * "My contact card". The order the Flutter app used.
     */
    fun find(index: List<SearchItemSummary>, link: ContactCardLink?): SearchItemSummary? {
        val active = index.filter { !it.archived && !it.trashed }
        if (link != null) {
            active.firstOrNull { it.itemId == link.itemId && it.vault == link.vault }?.let { return it }
            active.firstOrNull { it.itemId == link.itemId && it.kind == IDENTITY_KIND }?.let { return it }
        }
        active.firstOrNull { it.kind == IDENTITY_KIND && CONTACT_CARD_TAG in it.tags }?.let { return it }
        return active.firstOrNull {
            it.kind == IDENTITY_KIND && it.name.trim().lowercase(Locale.ROOT) == "my contact card"
        }
    }

    /** The `#Identity` fields for [contact], as the Flutter app wrote them. */
    fun identityFields(contact: SystemContact): List<ItemField> {
        var first = contact.givenName?.trim().orEmpty()
        var last = contact.familyName?.trim().orEmpty()
        if (first.isEmpty() && last.isEmpty()) {
            val parts = contact.displayName.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }
            if (parts.isNotEmpty()) {
                first = parts.first()
                if (parts.size > 1) last = parts.drop(1).joinToString(" ")
            }
        }
        if (first.isEmpty()) first = contact.displayName
        if (last.isEmpty()) last = first
        return buildList {
            add(field("firstName", first))
            add(field("lastName", last))
            contact.emails.firstOrNull()?.let { add(field("email", it)) }
            contact.phones.firstOrNull()?.let { add(field("phone", it)) }
            contact.company.nonBlank()?.let { add(field("company", it)) }
            contact.jobTitle.nonBlank()?.let { add(field("jobTitle", it)) }
            contact.street.nonBlank()?.let { add(field("street", it)) }
            contact.city.nonBlank()?.let { add(field("city", it)) }
            contact.state.nonBlank()?.let { add(field("region", it)) }
            contact.postalCode.nonBlank()?.let { add(field("postalCode", it)) }
            contact.country.nonBlank()?.let { add(field("country", it)) }
            contact.website.nonBlank()?.let { add(field("website", it)) }
        }
    }

    /**
     * The item to save for [contact]: a new favourite `#Identity` tagged
     * [CONTACT_CARD_TAG], or [existing] with the contact's fields merged
     * over its own. The existing card keeps its other fields, tags, URLs,
     * sections, archive state and its notes when it has some.
     */
    fun input(contact: SystemContact, existing: ItemDetail?): RichItemInput {
        val contactFields = identityFields(contact)
        val website = contact.website.nonBlank()?.trim()
        if (existing == null) {
            return RichItemInput(
                name = contact.displayName,
                kind = IDENTITY_KIND,
                fields = contactFields,
                notes = contact.note,
                tags = listOf(CONTACT_CARD_TAG),
                favorite = true,
                archived = false,
                urls = listOfNotNull(website?.let(::urlBinding)),
                sections = emptyList(),
            )
        }
        val fields = LinkedHashMap<String, ItemField>()
        existing.fields.filterNot { it.derived }.forEach { fields[it.key] = it }
        contactFields.forEach { fields[it.key] = it }
        val urls = LinkedHashMap<String, UrlBindingEntry>()
        existing.urls.forEach { urls[it.url.lowercase(Locale.ROOT)] = it }
        if (website != null) urls.putIfAbsent(website.lowercase(Locale.ROOT), urlBinding(website))
        return RichItemInput(
            name = contact.displayName,
            kind = IDENTITY_KIND,
            fields = fields.values.toList(),
            notes = existing.notes?.takeIf { it.isNotBlank() } ?: contact.note,
            tags = (existing.tags + CONTACT_CARD_TAG).distinct(),
            favorite = true,
            archived = existing.archived,
            urls = urls.values.toList(),
            sections = existing.sections,
        )
    }

    private fun field(key: String, value: String) = ItemField(key = key, value = value, derived = false)

    private fun urlBinding(url: String) = UrlBindingEntry(url = url, mode = "domain", label = null)

    private fun String?.nonBlank(): String? = this?.takeIf { it.isNotBlank() }
}
