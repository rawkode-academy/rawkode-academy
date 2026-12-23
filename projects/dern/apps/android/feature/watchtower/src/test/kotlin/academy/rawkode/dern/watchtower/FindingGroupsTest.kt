package academy.rawkode.dern.watchtower

import org.junit.Assert.assertEquals
import org.junit.Test

/** How the findings are put into words. */
class FindingGroupsTest {
    @Test
    fun aFindingIsToldApartByItsUserNameElseByItsVault() {
        assertEquals("alice@example.com", findingDetail(finding("weak").copy(username = "alice@example.com")))
        assertEquals("Personal", findingDetail(finding("weak")))
        assertEquals("The password is easy to guess.", findingDetail(finding("weak", item = null)))
    }
}
