package academy.rawkode.dern.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import academy.rawkode.dern.DernViewModel
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.validateTotpSecret
import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import com.google.zxing.qrcode.QRCodeWriter
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions

/** A QR code for [text], dark on white whatever the theme, so cameras read it. */
@Composable
internal fun QrCode(text: String, modifier: Modifier = Modifier) {
    val matrix = remember(text) {
        QRCodeWriter().encode(
            text,
            BarcodeFormat.QR_CODE,
            0,
            0,
            mapOf(EncodeHintType.MARGIN to 2),
        )
    }
    Canvas(
        modifier
            .widthIn(max = 280.dp)
            .fillMaxWidth()
            .aspectRatio(1f)
            .background(Color.White),
    ) {
        val cell = size.width / matrix.width
        for (y in 0 until matrix.height) {
            for (x in 0 until matrix.width) {
                if (matrix[x, y]) {
                    drawRect(Color.Black, Offset(x * cell, y * cell), Size(cell + 0.5f, cell + 0.5f))
                }
            }
        }
    }
}

/** Returns a function that opens the FLAG_SECURE camera and hands back a scanned `dernpair:` ticket. */
@Composable
internal fun rememberTicketScanner(onTicket: (String) -> Unit): () -> Unit {
    val launcher = rememberLauncherForActivityResult(ScanContract()) { result ->
        result.contents?.trim()?.takeIf { it.startsWith("dernpair:") }?.let(onTicket)
    }
    return {
        launcher.launch(
            ScanOptions()
                .setCaptureActivity(SecureCaptureActivity::class.java)
                .setDesiredBarcodeFormats(ScanOptions.QR_CODE)
                .setPrompt("Scan the Dern pairing code on the other device")
                .setBeepEnabled(false)
                .setOrientationLocked(false),
        )
    }
}

/** Returns a function that opens the FLAG_SECURE camera to scan an `otpauth://totp/...` QR code. */
@Composable
internal fun rememberTotpScanner(
    onSecret: (String) -> Unit,
    onError: (String) -> Unit,
): () -> Unit {
    val launcher = rememberLauncherForActivityResult(ScanContract()) { result ->
        val raw = result.contents?.trim() ?: return@rememberLauncherForActivityResult
        try {
            val validated = validateTotpSecret(raw)
            onSecret(validated)
        } catch (e: DernException) {
            val msg = (e as? DernException.Failed)?.reason ?: e.message ?: "Invalid TOTP QR code"
            onError(msg)
        } catch (e: Exception) {
            onError(e.message ?: "Invalid TOTP QR code")
        }
    }
    return {
        launcher.launch(
            ScanOptions()
                .setCaptureActivity(SecureCaptureActivity::class.java)
                .setDesiredBarcodeFormats(ScanOptions.QR_CODE)
                .setPrompt("Scan an authenticator otpauth:// QR code")
                .setBeepEnabled(false)
                .setOrientationLocked(false),
        )
    }
}

/** Returns a function that opens the FLAG_SECURE camera to scan a `DERN-A1-...` Secret Key QR code. */
@Composable
internal fun rememberSecretKeyScanner(onSecretKey: (String) -> Unit): () -> Unit {
    val launcher = rememberLauncherForActivityResult(ScanContract()) { result ->
        result.contents?.trim()?.takeIf { it.startsWith("DERN-", ignoreCase = true) }?.let(onSecretKey)
    }
    return {
        launcher.launch(
            ScanOptions()
                .setCaptureActivity(SecureCaptureActivity::class.java)
                .setDesiredBarcodeFormats(ScanOptions.QR_CODE)
                .setPrompt("Scan your Dern Emergency Kit Secret Key QR code")
                .setBeepEnabled(false)
                .setOrientationLocked(false),
        )
    }
}

/** Shows a ticket as a QR code, with the command for a computer to paste it into. */
@Composable
internal fun TicketPanel(ticket: String, command: String) {
    val context = LocalContext.current
    QrCode(ticket)
    Text(
        "Scan this with Dern on the other device. On a computer, run `$command` and paste the ticket.",
        style = MaterialTheme.typography.bodySmall,
    )
    OutlinedButton(onClick = { copy(context, "Pairing ticket", ticket, sensitive = true) }) {
        Icon(Icons.Filled.ContentCopy, contentDescription = null)
        Spacer(Modifier.size(8.dp))
        Text("Copy ticket")
    }
}

/** Adding another device to the account, vouched for by this phone. */
@Composable
internal fun AddDevice(vm: DernViewModel) {
    val state = vm.addDevice
    val scan = rememberTicketScanner { vm.addDevice(it) }
    Form {
        val added = state.added
        val approval = state.approval
        when {
            added != null -> {
                Text("Added ${added.name}", style = MaterialTheme.typography.titleMedium)
                Text(
                    "This phone vouched for it. Revoking this phone later also revokes it.",
                    style = MaterialTheme.typography.bodySmall,
                )
                Button(onClick = { vm.back() }, modifier = Modifier.fillMaxWidth()) { Text("Done") }
            }
            approval != null -> {
                Text(
                    "${approval.name} (${approval.kind}) wants to join.",
                    style = MaterialTheme.typography.titleMedium,
                )
                Text("Pairing code", style = MaterialTheme.typography.labelLarge)
                Text(
                    approval.code,
                    style = MaterialTheme.typography.displaySmall,
                    fontFamily = FontFamily.Monospace,
                    fontWeight = FontWeight.Bold,
                )
                Text(
                    "Only approve if the new device shows the same code.",
                    style = MaterialTheme.typography.bodySmall,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(onClick = { vm.decide(true) }) { Text("Codes match, approve") }
                    OutlinedButton(onClick = { vm.decide(false) }) { Text("Reject") }
                }
            }
            state.running -> {
                state.ticket?.let { TicketPanel(it, "dern device join --ticket -") }
                    ?: Text("Waiting for the new device…", style = MaterialTheme.typography.titleMedium)
                LinearProgressIndicator(Modifier.fillMaxWidth().padding(top = 8.dp))
                TextButton(onClick = { vm.back() }) { Text("Cancel") }
            }
            else -> {
                Text(
                    "This phone vouches for the new device, so you don't need the recovery kit.",
                    style = MaterialTheme.typography.bodyLarge,
                )
                Button(onClick = scan, modifier = Modifier.fillMaxWidth()) {
                    Icon(Icons.Filled.QrCodeScanner, contentDescription = null)
                    Spacer(Modifier.size(8.dp))
                    Text("Scan the new device's code")
                }
                Text(
                    "`dern device join` on a computer, or Dern on another phone, shows one.",
                    style = MaterialTheme.typography.bodySmall,
                )
                OutlinedButton(onClick = { vm.addDevice(null) }, modifier = Modifier.fillMaxWidth()) {
                    Text("Show a code for it to scan instead")
                }
            }
        }
    }
}
