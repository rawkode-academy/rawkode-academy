package academy.rawkode.dern.adapters

import android.provider.ContactsContract.CommonDataKinds
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** A picked contact maps to the contact card fields as the Flutter bridge mapped it. */
class SystemContactPickerTest {
    private val uri = "content://com.android.contacts/contacts/lookup/abc/7"

    @Test
    fun everyKindOfRowFillsItsField() {
        val contact = contactFromRows(
            uri,
            displayName = "  Ada Lovelace ",
            lookupKey = "abc",
            rows = listOf(
                ContactDataRow(CommonDataKinds.StructuredName.CONTENT_ITEM_TYPE, "Ada King", "Ada", "Lovelace"),
                ContactDataRow(CommonDataKinds.Email.CONTENT_ITEM_TYPE, "ada@example.com"),
                ContactDataRow(CommonDataKinds.Email.CONTENT_ITEM_TYPE, " ada@example.com "),
                ContactDataRow(CommonDataKinds.Email.CONTENT_ITEM_TYPE, "countess@example.com"),
                ContactDataRow(CommonDataKinds.Phone.CONTENT_ITEM_TYPE, "+44 20 7946 0000"),
                ContactDataRow(CommonDataKinds.Organization.CONTENT_ITEM_TYPE, "Analytical Engines", data4 = "Programmer"),
                ContactDataRow(
                    CommonDataKinds.StructuredPostal.CONTENT_ITEM_TYPE,
                    data1 = "12 St James's Square, London",
                    data4 = "12 St James's Square",
                    data7 = "London",
                    data8 = "Greater London",
                    data9 = "SW1Y 4JH",
                    data10 = "United Kingdom",
                ),
                ContactDataRow(CommonDataKinds.Website.CONTENT_ITEM_TYPE, "https://example.com"),
                ContactDataRow(CommonDataKinds.Note.CONTENT_ITEM_TYPE, "First programmer"),
                ContactDataRow("vnd.android.cursor.item/unknown", "ignored"),
            ),
        )

        assertEquals(uri, contact.contactUri)
        assertEquals("abc", contact.lookupKey)
        assertEquals("Ada Lovelace", contact.displayName)
        assertEquals("Ada", contact.givenName)
        assertEquals("Lovelace", contact.familyName)
        assertEquals(listOf("ada@example.com", "countess@example.com"), contact.emails)
        assertEquals(listOf("+44 20 7946 0000"), contact.phones)
        assertEquals("Analytical Engines", contact.company)
        assertEquals("Programmer", contact.jobTitle)
        assertEquals("12 St James's Square", contact.street)
        assertEquals("London", contact.city)
        assertEquals("Greater London", contact.state)
        assertEquals("SW1Y 4JH", contact.postalCode)
        assertEquals("United Kingdom", contact.country)
        assertEquals("https://example.com", contact.website)
        assertEquals("First programmer", contact.note)
    }

    @Test
    fun theNameFallsBackToTheStructuredNameThenAnEmailThenAPhone() {
        val structured = contactFromRows(
            uri,
            null,
            null,
            listOf(ContactDataRow(CommonDataKinds.StructuredName.CONTENT_ITEM_TYPE, "Ada King")),
        )
        assertEquals("Ada King", structured.displayName)

        val email = contactFromRows(uri, " ", null, listOf(ContactDataRow(CommonDataKinds.Email.CONTENT_ITEM_TYPE, "ada@example.com")))
        assertEquals("ada@example.com", email.displayName)

        val phone = contactFromRows(uri, null, null, listOf(ContactDataRow(CommonDataKinds.Phone.CONTENT_ITEM_TYPE, "+44 20")))
        assertEquals("+44 20", phone.displayName)

        val empty = contactFromRows(uri, null, " ", emptyList())
        assertEquals("My Contact Card", empty.displayName)
        assertNull(empty.lookupKey)
    }

    @Test
    fun aPostalAddressWithoutAStreetUsesTheFormattedAddress() {
        val contact = contactFromRows(
            uri,
            "Ada",
            null,
            listOf(ContactDataRow(CommonDataKinds.StructuredPostal.CONTENT_ITEM_TYPE, data1 = "12 St James's Square, London")),
        )
        assertEquals("12 St James's Square, London", contact.street)
    }
}
