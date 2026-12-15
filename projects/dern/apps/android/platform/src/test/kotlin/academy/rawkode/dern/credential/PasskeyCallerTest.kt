package academy.rawkode.dern.credential

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class PasskeyCallerTest {
    private val cert = "a".repeat(64)

    @Test
    fun aCallerThatStatedAnOriginTheListRefusedIsRefusedNotTreatedAsAnApp() {
        val caller = PasskeyCaller.of(
            packageName = "com.example.untrusted",
            certSha256s = listOf(cert),
            multipleSigners = false,
            originPopulated = true,
            statedOrigin = null,
        )
        assertTrue(caller is PasskeyCaller.Refused)
        assertEquals(
            PasskeyCaller.Refused("Untrusted caller attempted to specify an origin"),
            PasskeyCaller.of("com.example.untrusted", listOf(cert), false, true, "  "),
        )
    }

    @Test
    fun aBrowserPassesItsStatedOriginToRust() {
        assertEquals(
            PasskeyCaller.Browser("com.android.chrome", listOf(cert), "https://example.com"),
            PasskeyCaller.of("com.android.chrome", listOf(" $cert ", cert), false, true, " https://example.com "),
        )
    }

    @Test
    fun anAppIsItsPackageAndCertificates() {
        assertEquals(
            PasskeyCaller.App("com.example.bank", listOf(cert), multipleSigners = true),
            PasskeyCaller.of("com.example.bank", listOf(cert), true, false, null),
        )
    }

    @Test
    fun aCallerWithoutAPackageOrCertificateIsRefused() {
        assertTrue(PasskeyCaller.of(null, listOf(cert), false, false, null) is PasskeyCaller.Refused)
        assertTrue(PasskeyCaller.of(" ", listOf(cert), false, false, null) is PasskeyCaller.Refused)
        assertTrue(PasskeyCaller.of("com.example.bank", emptyList(), false, false, null) is PasskeyCaller.Refused)
        assertTrue(
            PasskeyCaller.of("com.android.chrome", listOf(""), false, true, "https://example.com")
                is PasskeyCaller.Refused,
        )
    }

    @Test
    fun theRequesterLabelIsTheOriginRustDerived() {
        val app = PasskeyCaller.App("com.example.bank", listOf(cert), false)
        assertEquals(
            "com.example.bank (android:apk-key-hash:abc)",
            passkeyRequesterLabel(app, "android:apk-key-hash:abc"),
        )
        val browser = PasskeyCaller.Browser("com.android.chrome", listOf(cert), "https://example.com")
        assertEquals("https://example.com", passkeyRequesterLabel(browser, "https://example.com"))
    }
}
