package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.UrlBindingEntry
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith

/** The contact card link (the Flutter build's JSON) and how a system contact becomes the card. */
@RunWith(AndroidJUnit4::class)
class ContactCardTest {
    @Test
    fun readsTheLinkTheFlutterBuildStored() {
        val stored = """{"vault":"at:space/v","itemId":"card","systemContactUri":"content://c/1",""" +
            """"systemLookupKey":"k","systemDisplayName":"Ada","lastSyncedAt":1700000000}"""

        val link = ContactCardLink.fromJson(stored)

        assertEquals(ContactCardLink("at:space/v", "card", "content://c/1", "k", "Ada", 1_700_000_000), link)
        assertEquals(link, ContactCardLink.fromJson(link!!.toJson()))
    }

    @Test
    fun anUnusableLinkIsIgnored() {
        assertNull(ContactCardLink.fromJson(null))
        assertNull(ContactCardLink.fromJson("not json"))
        assertNull(ContactCardLink.fromJson("""{"vault":"at:space/v"}"""))
        assertEquals(
            ContactCardLink("at:space/v", "card"),
            ContactCardLink.fromJson("""{"vault":" at:space/v ","itemId":"card"}"""),
        )
    }

    @Test
    fun theCardIsTheLinkedItemThenTheTaggedOneThenTheNamedOne() {
        val linked = searchItem("Linked", kind = IDENTITY_KIND, itemId = "linked")
        val tagged = searchItem("Tagged", kind = IDENTITY_KIND, tags = listOf(CONTACT_CARD_TAG), itemId = "tagged")
        val named = searchItem("My Contact Card", kind = IDENTITY_KIND, itemId = "named")
        val trashedTagged = searchItem("Old", kind = IDENTITY_KIND, tags = listOf(CONTACT_CARD_TAG), trashed = true)
        val link = ContactCardLink(linked.vault, "linked")

        assertEquals(linked, ContactCards.find(listOf(named, tagged, linked), link))
        assertEquals(tagged, ContactCards.find(listOf(named, tagged), link))
        assertEquals(named, ContactCards.find(listOf(named, trashedTagged), null))
        assertNull(ContactCards.find(listOf(searchItem("Login", tags = listOf(CONTACT_CARD_TAG))), null))
    }

    @Test
    fun aDisplayNameIsSplitWhenTheContactHasNoGivenName() {
        val fields = ContactCards.identityFields(systemContact("Ada King Lovelace")).associate { it.key to it.value }

        assertEquals("Ada", fields["firstName"])
        assertEquals("King Lovelace", fields["lastName"])
        assertEquals("ada@example.org", fields["email"])
        assertEquals("https://ada.example.org", fields["website"])
    }

    @Test
    fun anExistingCardKeepsWhatTheContactDoesNotReplace() {
        val existing = itemDetail(
            RichItemInput(
                name = "Me",
                kind = IDENTITY_KIND,
                fields = listOf(
                    ItemField("passport", "123", derived = false),
                    ItemField("email", "old@example.org", derived = false),
                    ItemField("computed", "x", derived = true),
                ),
                notes = "",
                tags = listOf("family"),
                favorite = false,
                archived = false,
                urls = listOf(UrlBindingEntry("HTTPS://ADA.EXAMPLE.ORG", "host", "Home")),
                sections = emptyList(),
            ),
            vault = "at:space/v",
            itemId = "card",
        )

        val input = ContactCards.input(systemContact(), existing)
        val fields = input.fields.associate { it.key to it.value }

        assertEquals("123", fields["passport"])
        assertEquals("ada@example.org", fields["email"])
        assertNull("derived fields are never written", fields["computed"])
        assertEquals(listOf("family", CONTACT_CARD_TAG), input.tags)
        assertEquals("the existing binding for the same site stays", listOf("HTTPS://ADA.EXAMPLE.ORG"), input.urls.map { it.url })
        assertEquals(true, input.favorite)
    }
}
