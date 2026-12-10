package academy.rawkode.dern.security

import android.content.Context
import android.content.pm.ApplicationInfo
import android.os.Build
import android.os.Debug
import academy.rawkode.dern.autofill.TrustedBrowsers
import java.io.File

/** Result returned by an [AppAttestationProvider] check (e.g. Play Integrity or local checks). */
enum class AttestationVerdict {
    TRUSTED,
    UNVERIFIED,
    COMPROMISED,
}

/** Structured result from [AppAttestationProvider.requestIntegrityVerdict]. */
data class AttestationResult(
    val verdict: AttestationVerdict,
    val providerName: String,
    val token: String? = null,
    val details: String? = null,
)

/**
 * Pluggable attestation hook allowing release builds with Google Play
 * Integrity or hardware key attestation to plug in without introducing
 * proprietary dependencies into the open-source core build.
 */
interface AppAttestationProvider {
    suspend fun requestIntegrityVerdict(context: Context, nonce: ByteArray): AttestationResult
}

/** Local tamper and debugger report for runtime security posture visibility. */
data class TamperReport(
    val isDebuggableBuild: Boolean,
    val debuggerAttached: Boolean,
    val testKeysDetected: Boolean,
    val suBinaryDetected: Boolean,
    val signatureDigestSha256: String?,
    val issues: List<String>,
) {
    val clean: Boolean get() = issues.isEmpty()
}

/** Default open-source attestation provider using local runtime tamper checks. */
object LocalDeviceIntegrityProvider : AppAttestationProvider {
    override suspend fun requestIntegrityVerdict(
        context: Context,
        nonce: ByteArray,
    ): AttestationResult {
        val report = IntegrityGuard.inspect(context)
        val verdict = when {
            report.debuggerAttached -> AttestationVerdict.COMPROMISED
            report.testKeysDetected || report.suBinaryDetected -> AttestationVerdict.UNVERIFIED
            else -> AttestationVerdict.TRUSTED
        }
        return AttestationResult(
            verdict = verdict,
            providerName = "local-tamper-guard",
            details = if (report.issues.isEmpty()) {
                "No runtime tampering or debugger indicators detected."
            } else {
                report.issues.joinToString("; ")
            },
        )
    }
}

/**
 * Runtime integrity and tamper inspection with a pluggable
 * [AppAttestationProvider] hook (Play Integrity or custom attestation).
 */
object IntegrityGuard {
    @Volatile
    private var attestationProvider: AppAttestationProvider = LocalDeviceIntegrityProvider

    private val SU_CANDIDATE_PATHS = listOf(
        "/system/bin/su",
        "/system/xbin/su",
        "/sbin/su",
        "/su/bin/su",
        "/data/local/bin/su",
        "/data/local/xbin/su",
    )

    fun registerProvider(provider: AppAttestationProvider) {
        attestationProvider = provider
    }

    suspend fun attest(context: Context, nonce: ByteArray): AttestationResult =
        attestationProvider.requestIntegrityVerdict(context, nonce)

    fun inspect(context: Context): TamperReport {
        val isDebuggable = (context.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0
        val debuggerAttached = Debug.isDebuggerConnected() || Debug.waitingForDebugger()
        val testKeys = Build.TAGS?.contains("test-keys", ignoreCase = true) == true
        val suDetected = SU_CANDIDATE_PATHS.any { runCatching { File(it).exists() }.getOrDefault(false) }
        val sig = TrustedBrowsers.apkCertSha256s(context, context.packageName).firstOrNull()

        val issues = buildList {
            if (isDebuggable) add("Debuggable APK build")
            if (debuggerAttached) add("Debugger attached")
            if (testKeys) add("OS built with test-keys")
            if (suDetected) add("Root binary (su) present on device")
        }
        return TamperReport(
            isDebuggableBuild = isDebuggable,
            debuggerAttached = debuggerAttached,
            testKeysDetected = testKeys,
            suBinaryDetected = suDetected,
            signatureDigestSha256 = sig,
            issues = issues,
        )
    }
}
