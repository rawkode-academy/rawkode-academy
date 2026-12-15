package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.GeneratedSecretInfo
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.SshKeyAlgorithm

/** Replacing an `#SshKey` item's key pair with one Rust generated. */
internal object SshKeys {
    /** The passphrase that sealed the old private key; the new one has none. */
    private const val PASSPHRASE_FIELD = "passphrase"

    /** The algorithm of the public key line [publicKey]: `ssh-ed25519` stays classic, anything else is the post-quantum kind. */
    fun algorithmOf(publicKey: String): SshKeyAlgorithm =
        if (publicKey.trim().startsWith("ssh-ed25519 ")) SshKeyAlgorithm.ED25519 else SshKeyAlgorithm.MLDSA44_ED25519

    /** The comment of the public key line [publicKey] (its third part), or none. */
    fun commentOf(publicKey: String): String =
        publicKey.trim().split(Regex("\\s+"), limit = 3).getOrNull(2)?.trim().orEmpty()

    /**
     * [existing] with [generated]'s private and public keys, every other
     * field, the notes, tags, flags, URLs and sections as they were, and no
     * passphrase. Derived fields are Rust's, so they are left out.
     */
    fun replaced(existing: ItemDetail, generated: GeneratedSecretInfo): RichItemInput {
        val kept = existing.fields.filterNot {
            it.derived || it.key == PRIVATE_KEY_FIELD || it.key == PUBLIC_KEY_FIELD || it.key == PASSPHRASE_FIELD
        }
        val keys = listOf(
            ItemField(key = PRIVATE_KEY_FIELD, value = generated.value, derived = false),
            ItemField(key = PUBLIC_KEY_FIELD, value = generated.publicValue.orEmpty(), derived = false),
        )
        return RichItemInput(
            name = existing.name,
            kind = existing.kind,
            fields = keys + kept,
            notes = existing.notes,
            tags = existing.tags,
            favorite = existing.favorite,
            archived = existing.archived,
            urls = existing.urls,
            sections = existing.sections,
        )
    }
}
