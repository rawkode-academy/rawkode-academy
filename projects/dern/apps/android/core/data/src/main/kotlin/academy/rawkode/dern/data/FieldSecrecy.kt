package academy.rawkode.dern.data

import academy.rawkode.dern.core.ItemDetail
import kotlinx.coroutines.CancellationException

/**
 * Which of an item's fields are secret: masked until revealed and copied
 * as secrets (S16). Rust decides; Kotlin only asks it about every field and
 * never looks at a key name itself. A field is secret when any of Rust's
 * answers says so:
 * - [isSecretField], `dern_session`'s rule for a key nothing declares
 *   (secret by default; only a short list of descriptive keys is public);
 * - [declaredSecretFields], the keys the vault's type marks secret and the
 *   derived ones its CUE defines (`#Database.url` interpolates the
 *   password);
 * - the field's own `derived` flag, for the same reason.
 *
 * When the declarations cannot be read, every field is secret.
 */
class FieldSecrecy(
    private val declaredSecretFields: suspend (vault: String, kind: String) -> List<String>,
    private val isSecretField: suspend (kind: String, key: String) -> Boolean,
    private val isSecretCustomField: suspend (kind: String, fieldKind: String) -> Boolean,
) {
    /** Over the repository's Rust calls. */
    constructor(repository: DernRepository) : this(
        repository::secretFields,
        repository::isSecretField,
        repository::isSecretCustomField,
    )

    /** The keys of [item]'s fields that are secret. */
    suspend fun secretKeys(item: ItemDetail): Set<String> {
        val derived = item.fields.filter { it.derived }.mapTo(LinkedHashSet()) { it.key }
        val secret = secretKeys(item.vault, item.kind, item.fields.map { it.key })
        return item.fields.map { it.key }.filterTo(LinkedHashSet()) { it in derived || it in secret }
    }

    /**
     * Which of [keys] an item of [kind] in [vault] holds as secrets: the
     * editor asks before it shows a field, so a secret is typed into a
     * secret field. When the declarations cannot be read, every key is.
     */
    suspend fun secretKeys(vault: String, kind: String, keys: Collection<String>): Set<String> {
        val declared = try {
            declaredSecretFields(vault, kind).toSet()
        } catch (e: CancellationException) {
            throw e
        } catch (_: DernFailure) {
            return keys.toCollection(LinkedHashSet())
        }
        return keys.filterTo(LinkedHashSet()) { it in declared || ruledSecret(kind, it) }
    }

    /** The kinds of [item]'s custom fields, such as `concealed`, whose values are masked. */
    suspend fun secretCustomKinds(item: ItemDetail): Set<String> =
        item.sections.flatMap { it.fields }.mapTo(LinkedHashSet()) { it.kind }
            .filterTo(LinkedHashSet()) { fieldKind -> orSecret { isSecretCustomField(item.kind, fieldKind) } }

    /** Rust's rule for [key]; a field Rust cannot answer for is secret. */
    private suspend fun ruledSecret(kind: String, key: String): Boolean = orSecret { isSecretField(kind, key) }

    private suspend fun orSecret(rule: suspend () -> Boolean): Boolean = try {
        rule()
    } catch (e: CancellationException) {
        throw e
    } catch (_: DernFailure) {
        true
    }
}
