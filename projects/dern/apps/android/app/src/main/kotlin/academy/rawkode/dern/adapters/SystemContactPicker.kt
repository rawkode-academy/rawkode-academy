package academy.rawkode.dern.adapters

import academy.rawkode.dern.data.ContactPicker
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.SystemContact
import android.app.Activity
import android.content.ContentResolver
import android.content.Intent
import android.net.Uri
import android.provider.ContactsContract
import android.provider.ContactsContract.CommonDataKinds
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** One data row of a contact: its MIME type and the `DATA1`..`DATA10` columns the mapping reads. */
data class ContactDataRow(
    val mimeType: String?,
    val data1: String? = null,
    val data2: String? = null,
    val data3: String? = null,
    val data4: String? = null,
    val data7: String? = null,
    val data8: String? = null,
    val data9: String? = null,
    val data10: String? = null,
)

/**
 * [ContactPicker] over the system contact picker, salvaged from the
 * Flutter bridge. The picker grants read access to the one contact the
 * user picks; Dern asks for no contacts permission.
 */
class SystemContactPicker(
    private val host: ActivityHost,
    private val resolver: ContentResolver,
    private val io: CoroutineDispatcher = Dispatchers.IO,
) : ContactPicker {
    override suspend fun pickContact(): SystemContact? {
        val intent = Intent(Intent.ACTION_PICK, ContactsContract.Contacts.CONTENT_URI)
        val result = host.launchForResult(intent, NO_PICKER_TEXT)
        val uri = result.data?.data?.takeIf { result.resultCode == Activity.RESULT_OK } ?: return null
        return withContext(io) {
            try {
                read(uri)
            } catch (_: Exception) {
                throw DernFailure.Failed(READ_FAILED_TEXT)
            }
        }
    }

    private fun read(uri: Uri): SystemContact {
        var displayName: String? = null
        var lookupKey: String? = null
        resolver.query(
            uri,
            arrayOf(ContactsContract.Contacts.DISPLAY_NAME_PRIMARY, ContactsContract.Contacts.LOOKUP_KEY),
            null,
            null,
            null,
        )?.use { cursor ->
            if (cursor.moveToFirst()) {
                displayName = cursor.text(ContactsContract.Contacts.DISPLAY_NAME_PRIMARY)
                lookupKey = cursor.text(ContactsContract.Contacts.LOOKUP_KEY)
            }
        }
        // The data rows are a bonus: a provider that refuses them still
        // gives the name.
        val rows = runCatching { dataRows(uri) }.getOrDefault(emptyList())
        return contactFromRows(uri.toString(), displayName, lookupKey, rows)
    }

    private fun dataRows(uri: Uri): List<ContactDataRow> {
        val entity = Uri.withAppendedPath(uri, ContactsContract.Contacts.Entity.CONTENT_DIRECTORY)
        val columns = arrayOf(
            ContactsContract.Contacts.Entity.MIMETYPE,
            ContactsContract.Contacts.Entity.DATA1,
            ContactsContract.Contacts.Entity.DATA2,
            ContactsContract.Contacts.Entity.DATA3,
            ContactsContract.Contacts.Entity.DATA4,
            ContactsContract.Contacts.Entity.DATA7,
            ContactsContract.Contacts.Entity.DATA8,
            ContactsContract.Contacts.Entity.DATA9,
            ContactsContract.Contacts.Entity.DATA10,
        )
        val rows = mutableListOf<ContactDataRow>()
        resolver.query(entity, columns, null, null, null)?.use { cursor ->
            while (cursor.moveToNext()) {
                rows += ContactDataRow(
                    mimeType = cursor.text(ContactsContract.Contacts.Entity.MIMETYPE),
                    data1 = cursor.text(ContactsContract.Contacts.Entity.DATA1),
                    data2 = cursor.text(ContactsContract.Contacts.Entity.DATA2),
                    data3 = cursor.text(ContactsContract.Contacts.Entity.DATA3),
                    data4 = cursor.text(ContactsContract.Contacts.Entity.DATA4),
                    data7 = cursor.text(ContactsContract.Contacts.Entity.DATA7),
                    data8 = cursor.text(ContactsContract.Contacts.Entity.DATA8),
                    data9 = cursor.text(ContactsContract.Contacts.Entity.DATA9),
                    data10 = cursor.text(ContactsContract.Contacts.Entity.DATA10),
                )
            }
        }
        return rows
    }

    private fun android.database.Cursor.text(column: String): String? {
        val index = getColumnIndex(column)
        return if (index >= 0) getString(index) else null
    }

    private companion object {
        const val NO_PICKER_TEXT = "No app on this device can pick a contact."
        const val READ_FAILED_TEXT = "The contact could not be read."
    }
}

/**
 * Maps a picked contact's rows to a [SystemContact], as the Flutter bridge
 * did: the first value of each single field wins, emails and phones are
 * kept once each in order, and the name falls back to the structured name,
 * then the first email or phone, then "My Contact Card".
 */
fun contactFromRows(
    contactUri: String,
    displayName: String?,
    lookupKey: String?,
    rows: List<ContactDataRow>,
): SystemContact {
    var name = displayName.clean()
    var givenName: String? = null
    var familyName: String? = null
    var company: String? = null
    var jobTitle: String? = null
    var street: String? = null
    var city: String? = null
    var state: String? = null
    var postalCode: String? = null
    var country: String? = null
    var website: String? = null
    var note: String? = null
    val emails = mutableListOf<String>()
    val phones = mutableListOf<String>()

    for (row in rows) {
        val data1 = row.data1.clean()
        when (row.mimeType) {
            CommonDataKinds.StructuredName.CONTENT_ITEM_TYPE -> {
                givenName = givenName ?: row.data2.clean()
                familyName = familyName ?: row.data3.clean()
                name = name ?: data1
            }
            CommonDataKinds.Email.CONTENT_ITEM_TYPE -> if (data1 != null && data1 !in emails) emails += data1
            CommonDataKinds.Phone.CONTENT_ITEM_TYPE -> if (data1 != null && data1 !in phones) phones += data1
            CommonDataKinds.Organization.CONTENT_ITEM_TYPE -> {
                company = company ?: data1
                jobTitle = jobTitle ?: row.data4.clean()
            }
            CommonDataKinds.StructuredPostal.CONTENT_ITEM_TYPE -> {
                street = street ?: row.data4.clean() ?: data1
                city = city ?: row.data7.clean()
                state = state ?: row.data8.clean()
                postalCode = postalCode ?: row.data9.clean()
                country = country ?: row.data10.clean()
            }
            CommonDataKinds.Website.CONTENT_ITEM_TYPE -> website = website ?: data1
            CommonDataKinds.Note.CONTENT_ITEM_TYPE -> note = note ?: data1
        }
    }

    return SystemContact(
        contactUri = contactUri,
        lookupKey = lookupKey.clean(),
        displayName = name ?: emails.firstOrNull() ?: phones.firstOrNull() ?: DEFAULT_CONTACT_NAME,
        givenName = givenName,
        familyName = familyName,
        emails = emails,
        phones = phones,
        company = company,
        jobTitle = jobTitle,
        street = street,
        city = city,
        state = state,
        postalCode = postalCode,
        country = country,
        website = website,
        note = note,
    )
}

private const val DEFAULT_CONTACT_NAME = "My Contact Card"

private fun String?.clean(): String? = this?.trim()?.takeIf { it.isNotEmpty() }
