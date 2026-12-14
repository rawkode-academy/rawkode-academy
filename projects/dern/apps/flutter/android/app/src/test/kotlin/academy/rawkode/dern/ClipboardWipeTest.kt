package academy.rawkode.dern

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ClipboardWipeTest {
    private val copiedAt = 1_700_000_000_000L

    @Test fun clipFromTheCopyOrEarlierIsCleared() {
        assertTrue(clipIsFromCopy(copiedAt, copiedAt))
        assertTrue(clipIsFromCopy(copiedAt + 1_000L, copiedAt))
        assertTrue(clipIsFromCopy(copiedAt - 60_000L, copiedAt))
    }

    @Test fun unreadableClipIsClearedAfterProcessRestart() {
        // A fresh process in the background cannot read the description on
        // Android 10+; the secret must not be left behind.
        assertTrue(clipIsFromCopy(null, copiedAt))
    }

    @Test fun laterClipFromAnotherAppIsKept() {
        assertFalse(clipIsFromCopy(copiedAt + 10_000L, copiedAt))
    }
}
