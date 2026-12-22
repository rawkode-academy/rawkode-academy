package academy.rawkode.dern.data

import academy.rawkode.dern.core.ItemDetail

/**
 * The version of an item that an edit was made from. Holds no secret.
 *
 * @property vault the vault the item lives in, which for a shared item is
 *   not the one that links to it.
 */
data class EditedItem(val vault: String, val itemId: String, val version: ULong)

/** What an edit of this item replaces. */
fun ItemDetail.edited(): EditedItem = EditedItem(vault, itemId, version)
