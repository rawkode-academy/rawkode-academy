package academy.rawkode.dern.transfer

import academy.rawkode.dern.core.ImportSourceFormat
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Detection by magic bytes first, then the file name, then the header. */
class ImportFormatsTest {
    private fun detect(name: String?, text: String, preferOnePassword: Boolean = false) =
        detectImportFormat(name, text.toByteArray(), preferOnePassword)

    @Test
    fun magicBytesWinOverTheExtension() {
        val backup = "DERNBKP1".toByteArray() + byteArrayOf(0, 1, 2)
        assertEquals(ImportSourceFormat.DERN_BACKUP, detectImportFormat("renamed.csv", backup))

        val kdbx = byteArrayOf(0x03, 0xD9.toByte(), 0xA2.toByte(), 0x9A.toByte(), 0x67, 0xFB.toByte(), 0x4B, 0xB5.toByte())
        assertEquals(ImportSourceFormat.KEE_PASS_KDBX, detectImportFormat("database.json", kdbx))

        val zip = byteArrayOf(0x50, 0x4B, 0x03, 0x04)
        assertEquals(ImportSourceFormat.ONE_PASSWORD1_PUX, detectImportFormat("export", zip))
    }

    @Test
    fun extensionsPickTheirFormat() {
        assertEquals(ImportSourceFormat.ONE_PASSWORD1_PUX, detect("Export.1PUX", "not a zip"))
        assertEquals(ImportSourceFormat.KEE_PASS_KDBX, detect("vault.kdbx", "x"))
        assertEquals(ImportSourceFormat.DERN_BACKUP, detect("dern-20261215.dern-backup", "x"))
        assertEquals(ImportSourceFormat.DOT_ENV, detect(".env", "A=1"))
        assertEquals(ImportSourceFormat.DOT_ENV, detect("production.env", "A=1"))
    }

    @Test
    fun jsonIsToldApartByItsKeys() {
        assertEquals(ImportSourceFormat.BITWARDEN_JSON, detect("export.json", """{"encrypted":false,"folders":[],"items":[]}"""))
        assertEquals(ImportSourceFormat.FIDO_CXF, detect("passkeys.json", """{"version":{},"exporterRpId":"x","accounts":[]}"""))
        assertEquals(ImportSourceFormat.JSON_SECRETS, detect("secrets.json", """{"API_KEY":"abc"}"""))
    }

    @Test
    fun csvIsToldApartByItsHeader() {
        assertEquals(
            ImportSourceFormat.BITWARDEN_CSV,
            detect("bitwarden.csv", "folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp"),
        )
        assertEquals(ImportSourceFormat.ONE_PASSWORD_CSV, detect("1p.csv", "Title,Website,Username,Password,OTPSecret,Vault"))
        assertEquals(ImportSourceFormat.BROWSER_AUTO_CSV, detect("Chrome Passwords.csv", "\uFEFFname,url,username,password,note"))
        assertEquals(ImportSourceFormat.BROWSER_AUTO_CSV, detect("passwords.csv", "Title,URL,Username,Password,Notes,OTPAuth"))
        assertEquals(ImportSourceFormat.ONE_PASSWORD_CSV, detect("export.csv", "name,url,username,password", preferOnePassword = true))
    }

    @Test
    fun pastedTextIsDetectedByItsContent() {
        assertEquals(ImportSourceFormat.DOT_ENV, detectPastedFormat("# comment\nAPI_KEY=abc\n".toByteArray()))
        assertEquals(ImportSourceFormat.JSON_SECRETS, detectPastedFormat("  {\"A\": \"b\"}".toByteArray()))
        assertEquals(ImportSourceFormat.BROWSER_AUTO_CSV, detectPastedFormat("name,url,username,password\n".toByteArray()))
    }

    @Test
    fun onlyEncryptedFormatsNeedAPassword() {
        assertTrue(ImportSourceFormat.KEE_PASS_KDBX.needsPassword)
        assertTrue(ImportSourceFormat.DERN_BACKUP.needsPassword)
        ImportSourceFormat.entries
            .filter { it != ImportSourceFormat.KEE_PASS_KDBX && it != ImportSourceFormat.DERN_BACKUP }
            .forEach { assertFalse(it.name, it.needsPassword) }
    }

    @Test
    fun everyFormatHasALabel() {
        assertEquals(ImportSourceFormat.entries.size, ImportSourceFormat.entries.map { it.label }.toSet().size)
    }
}
