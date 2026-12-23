package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.FieldTier
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** The words, order and addresses the vaults screens show for an item. */
class FieldLabelsTest {
    @Test
    fun aKeyReadsAsWords() {
        assertEquals("First name", fieldLabel("firstName"))
        assertEquals("One-time code", fieldLabel("totp"))
        assertEquals("IBAN", fieldLabel("iban"))
        assertEquals("first name", fieldLabelInSentence("firstName"))
        assertEquals("IBAN", fieldLabelInSentence("iban"))
    }

    @Test
    fun fieldsFollowTheirTypeWithTheCodeAfterThePassword() {
        val fields = listOf("notesUrl", "password", "totp", "url", "username").map(::field)

        assertEquals(
            listOf("username", "password", "totp", "url", "notesUrl"),
            orderedFields(fields, listOf("username", "password", "url", "totp")).map { it.key },
        )
    }

    @Test
    fun theUserNameComesBeforeThePasswordWithoutATypeEither() {
        assertEquals(
            listOf("username", "password", "aaa"),
            orderedFields(listOf("aaa", "password", "username").map(::field), emptyList()).map { it.key },
        )
    }

    @Test
    fun aSiteNameNeverCarriesCredentialsOrAPath() {
        assertEquals("example.com", siteName(listOf("https://www.example.com/login?next=1")))
        assertEquals("example.com:8443", siteName(listOf("https://user:secret@example.com:8443/")))
        assertEquals("example.com", siteName(listOf("androidapp://com.example", "http://example.com#top")))
        assertNull(siteName(listOf("androidapp://com.example")))
        assertNull(siteName(emptyList()))
    }

    @Test
    fun aRowSaysWhoSignsInElseWhereElseWhatItIs() {
        assertEquals("sam@example.com", itemSubtitle("#Login", "sam@example.com", "example.com"))
        assertEquals("example.com · Work", itemSubtitle("#Login", null, "example.com", "Work", null))
        assertEquals("Payment card", itemSubtitle("#CreditCard", null, null))
        val card = searchItem("Everyday card", kind = "#CreditCard", cardEnding = "4417")
        assertEquals("Ends 4417", itemSubtitle(card.kind, card.knownAs, null))
    }

    private fun field(key: String) =
        DetailField(key = key, value = "value", secret = false, tier = FieldTier.PRIMARY, totp = false)
}
