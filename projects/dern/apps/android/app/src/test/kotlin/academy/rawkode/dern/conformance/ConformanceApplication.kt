package academy.rawkode.dern.conformance

import academy.rawkode.dern.AppContainer
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.data.DeviceKeyVault
import academy.rawkode.dern.data.PresencePublicKey
import academy.rawkode.dern.data.PresenceSigner
import academy.rawkode.dern.data.StagedDeviceKey
import academy.rawkode.dern.data.UnlockPurpose
import academy.rawkode.dern.root.RootDependencies
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import java.io.File
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.util.Collections

/**
 * The native app as it ships, for the security conformance suite: the
 * manifest's [academy.rawkode.dern.NativeDernApplication] behaviour (Rust
 * owns the session, through the real `withSession` client of the host
 * dern-mobile build) and the app's own [AppContainer], with stand-ins only
 * for the two Keystore keys a JVM cannot hold.
 *
 * The client is made on first use, so [enrol] writes the enrolled keyring
 * into the client's home before anything reaches it.
 */
class ConformanceApplication : DernApplication(), RootDependencies.Provider {
    override val rustOwnsSession: Boolean
        get() = true

    /** The device key the fixture sealed the keyring with. */
    val deviceKeys = FixtureDeviceKeyVault()

    /** The presence key Rust enrols at the first unlock. */
    val presence = FixturePresenceSigner()

    /** The app's object graph over the real core. */
    val container: AppContainer by lazy { AppContainer(this, { deviceKeys }, { presence }) }

    override val rootDependencies: RootDependencies
        get() = container

    /**
     * Writes an enrolled device, sealed with the device key `[7; 32]`, into
     * the client's home (`filesDir/dern`), with the `enrolled_keyring`
     * example `scripts/android.sh` builds.
     */
    fun enrol() {
        val library = File(System.getProperty("uniffi.component.dern_mobile.libraryOverride").orEmpty())
        assertTrue("build the host dern-mobile with scripts/android.sh: missing $library", library.isFile)
        val fixture = File(System.getProperty("dern.enrolledKeyring").orEmpty())
        assertTrue("build the enrolled_keyring example with scripts/android.sh: missing $fixture", fixture.canExecute())
        val home = File(filesDir, "dern")
        val process = ProcessBuilder(fixture.path, home.path).redirectErrorStream(true).start()
        val output = process.inputStream.bufferedReader().readText()
        assertEquals(output, 0, process.waitFor())
    }
}

/**
 * The Keystore device key as the fixture sealed it. Every unwrap hands out
 * a new copy, kept so a test can check the app zeroed it; [gate], when
 * set, holds the next unwrap, as a prompt the user has not answered yet.
 */
class FixtureDeviceKeyVault : DeviceKeyVault {
    override val stored = true
    override val available = true
    override val strongBiometricAvailable = true
    override val biometricOnly = false

    val prompts: MutableList<UnlockPurpose> = Collections.synchronizedList(mutableListOf())
    val handedOut: MutableList<ByteArray> = Collections.synchronizedList(mutableListOf())

    @Volatile var gate: CompletableDeferred<Unit>? = null

    /** Completed when an unwrap reaches the [gate]. */
    @Volatile var waiting: CompletableDeferred<Unit>? = null

    override suspend fun create(biometricOnly: Boolean): StagedDeviceKey = error("the fixture keeps its one device key")

    override suspend fun unwrap(purpose: UnlockPurpose): ByteArray {
        prompts += purpose
        gate?.let { held ->
            gate = null
            waiting?.complete(Unit)
            held.await()
        }
        return ByteArray(32) { 7 }.also { handedOut += it }
    }

    override fun deleteStoredKey() {}
}

/** A software P-256 presence key, as the Keystore would make it, signing behind a (pretend) fresh prompt. */
class FixturePresenceSigner : PresenceSigner {
    private val keyPair: KeyPair = KeyPairGenerator.getInstance("EC")
        .apply { initialize(ECGenParameterSpec("secp256r1")) }
        .generateKeyPair()
    private var created = true

    val prompts: MutableList<UnlockPurpose> = Collections.synchronizedList(mutableListOf())

    override suspend fun publicKey(biometricOnly: Boolean): PresencePublicKey =
        PresencePublicKey(keyPair.public.encoded, created).also { created = false }

    override suspend fun sign(biometricOnly: Boolean, purpose: UnlockPurpose, message: ByteArray): ByteArray {
        prompts += purpose
        return Signature.getInstance("SHA256withECDSA").run {
            initSign(keyPair.private)
            update(message)
            sign()
        }
    }
}
