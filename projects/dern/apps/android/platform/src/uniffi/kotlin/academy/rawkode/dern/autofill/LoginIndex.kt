package academy.rawkode.dern.autofill

import android.os.SystemClock
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.core.CardEntry
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.IdentityEntry
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.LoginEntry
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.TotpEntry
import academy.rawkode.dern.core.UrlBindingEntry
import academy.rawkode.dern.core.autofillMatches
import academy.rawkode.dern.core.autofillSaveTarget
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import java.util.concurrent.atomic.AtomicLong

/** Non-secret item summary across cached vaults for manual autofill selection. */
data class ManualItemEntry(
    val vault: String,
    val vaultName: String,
    val name: String,
    val kind: String,
    val tags: List<String>,
    val favorite: Boolean,
    val hasTotp: Boolean,
    val subtitle: String? = null,
    val searchHint: String? = null,
)

/**
 * Whether this item is saved for the web page or app that asks for it, by the
 * same rules as the login chooser. Items with no url never match.
 */
fun ItemDetail.matchesFillTarget(
    webDomain: String?,
    webScheme: String?,
    packageName: String?,
    certs: List<String>,
): Boolean {
    val entry = LoginEntry(
        vault = vault,
        vaultName = "",
        name = name,
        username = null,
        url = fields.firstOrNull { it.key == "url" }?.value,
        urlBindings = urls,
    )
    return autofillMatches(listOf(entry), webDomain, webScheme, packageName, certs).isNotEmpty()
}

/**
 * Saves [detail] with an `androidapp://` binding for [packageName] pinned to
 * the signing certificate [certSha256], unless it already has that binding,
 * so the login matches this app (and only an app signed the same way) from
 * now on. Call it only after the user confirmed the app.
 */
suspend fun rememberAppForLogin(
    app: DernApplication,
    client: DernClient,
    detail: ItemDetail,
    packageName: String,
    certSha256: String,
) {
    val saveTarget = autofillSaveTarget(null, null, packageName, certSha256)
    val primaryUrl = detail.fields.firstOrNull { it.key == "url" }?.value
    val existingUrls = detail.urls.map { it.url to it.mode }
    if (!mergeAppUrlBinding(primaryUrl, existingUrls, saveTarget.url)) return
    val updatedUrls = detail.urls + UrlBindingEntry(
        url = saveTarget.url,
        mode = "exact",
        label = packageName,
    )
    client.queueOfflineWrite(
        detail.vault, null, "save",
        RichItemInput(
            name = detail.name,
            kind = detail.kind,
            fields = detail.fields.filterNot { it.derived },
            notes = detail.notes,
            tags = detail.tags,
            favorite = detail.favorite,
            archived = detail.archived,
            urls = updatedUrls,
            sections = detail.sections,
        ),
    )
    app.runtime.scheduleSync()
    LoginIndex.clear()
}

/** Converts a [TotpEntry] into a [LoginEntry] so existing URL/app matching applies identically. */
fun TotpEntry.toLoginEntry(): LoginEntry = LoginEntry(
    vault = vault,
    vaultName = vaultName,
    name = name,
    username = username,
    url = url,
    urlBindings = urlBindings,
)

/**
 * Non-secret autofill summaries (logins, payment cards, identities, TOTP items,
 * and cached vault item names) kept in memory while Dern is unlocked so autofill
 * queries need no network. Never written to disk and cleared synchronously on
 * lock or mutation.
 */
object LoginIndex {
    private const val MAX_AGE_MS = 5 * 60 * 1000L
    private val mutex = Mutex()
    private val generation = AtomicLong(0L)

    @Volatile
    private var entries: List<LoginEntry>? = null

    @Volatile
    private var cardEntries: List<CardEntry>? = null

    @Volatile
    private var identityEntries: List<IdentityEntry>? = null

    @Volatile
    private var totpEntries: List<TotpEntry>? = null

    @Volatile
    private var allItemEntries: List<ManualItemEntry>? = null

    @Volatile
    private var loadedAt = 0L

    @Volatile
    private var cardsLoadedAt = 0L

    @Volatile
    private var identitiesLoadedAt = 0L

    @Volatile
    private var totpsLoadedAt = 0L

    @Volatile
    private var allItemsLoadedAt = 0L

    suspend fun get(client: DernClient): List<LoginEntry> = mutex.withLock {
        val startGen = generation.get()
        val cached = entries
        if (cached != null && SystemClock.elapsedRealtime() - loadedAt < MAX_AGE_MS) {
            return cached
        }
        val loaded = client.logins()
        if (generation.get() == startGen && client.status() == DeviceStatus.UNLOCKED) {
            entries = loaded
            loadedAt = SystemClock.elapsedRealtime()
        }
        loaded
    }

    suspend fun cards(client: DernClient): List<CardEntry> = mutex.withLock {
        val startGen = generation.get()
        val cached = cardEntries
        if (cached != null && SystemClock.elapsedRealtime() - cardsLoadedAt < MAX_AGE_MS) {
            return cached
        }
        val loaded = client.creditCards()
        if (generation.get() == startGen && client.status() == DeviceStatus.UNLOCKED) {
            cardEntries = loaded
            cardsLoadedAt = SystemClock.elapsedRealtime()
        }
        loaded
    }

    suspend fun identities(client: DernClient): List<IdentityEntry> = mutex.withLock {
        val startGen = generation.get()
        val cached = identityEntries
        if (cached != null && SystemClock.elapsedRealtime() - identitiesLoadedAt < MAX_AGE_MS) {
            return cached
        }
        val loaded = client.identities()
        if (generation.get() == startGen && client.status() == DeviceStatus.UNLOCKED) {
            identityEntries = loaded
            identitiesLoadedAt = SystemClock.elapsedRealtime()
        }
        loaded
    }

    suspend fun totps(client: DernClient): List<TotpEntry> = mutex.withLock {
        val startGen = generation.get()
        val cached = totpEntries
        if (cached != null && SystemClock.elapsedRealtime() - totpsLoadedAt < MAX_AGE_MS) {
            return cached
        }
        val loaded = client.totpEntries()
        if (generation.get() == startGen && client.status() == DeviceStatus.UNLOCKED) {
            totpEntries = loaded
            totpsLoadedAt = SystemClock.elapsedRealtime()
        }
        loaded
    }

    suspend fun allItems(client: DernClient): List<ManualItemEntry> = mutex.withLock {
        val startGen = generation.get()
        val cached = allItemEntries
        if (cached != null && SystemClock.elapsedRealtime() - allItemsLoadedAt < MAX_AGE_MS) {
            return cached
        }
        val vaults = client.cachedVaults()
            .ifEmpty { runCatching { client.vaults() }.getOrDefault(emptyList()) }
        val loginsByKey = (entries ?: runCatching { client.logins() }.getOrDefault(emptyList()))
            .associateBy { it.vault to it.name }
        val loaded = vaults.flatMap { vault ->
            runCatching { client.items(vault.reference) }.getOrDefault(emptyList())
                .asSequence()
                .filter { !it.archived && !it.trashed }
                .map { item ->
                    val login = loginsByKey[vault.reference to item.name]
                    ManualItemEntry(
                        vault = vault.reference,
                        vaultName = vault.name,
                        name = item.name,
                        kind = item.kind,
                        tags = item.tags,
                        favorite = item.favorite,
                        hasTotp = item.hasTotp,
                        subtitle = login?.username,
                        searchHint = listOfNotNull(login?.username, login?.url)
                            .joinToString(" ")
                            .takeIf { it.isNotBlank() },
                    )
                }
                .toList()
        }.sortedWith(
            compareByDescending<ManualItemEntry> { it.favorite }
                .thenBy { it.name.lowercase() }
                .thenBy { it.vaultName.lowercase() },
        )
        if (generation.get() == startGen && client.status() == DeviceStatus.UNLOCKED) {
            allItemEntries = loaded
            allItemsLoadedAt = SystemClock.elapsedRealtime()
        }
        loaded
    }

    /** Forgets all cached autofill entries: on lock, and after anything is written. */
    fun clear() {
        generation.incrementAndGet()
        entries = null
        cardEntries = null
        identityEntries = null
        totpEntries = null
        allItemEntries = null
        loadedAt = 0L
        cardsLoadedAt = 0L
        identitiesLoadedAt = 0L
        totpsLoadedAt = 0L
        allItemsLoadedAt = 0L
    }
}
