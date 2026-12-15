package academy.rawkode.dern.autofill

import android.app.Activity
import android.content.Intent
import android.graphics.Typeface
import android.os.Bundle
import android.util.TypedValue
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import androidx.activity.OnBackPressedCallback
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.DernClipboard
import academy.rawkode.dern.client
import academy.rawkode.dern.core.AutofillTarget
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.FillFieldChoice
import academy.rawkode.dern.core.OverrideConfirmation
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/**
 * Floating text-selection action ("Replace with Dern") handled via
 * `Intent.ACTION_PROCESS_TEXT`. Uses any highlighted text as an initial search
 * query across cached vaults and lets the user pick any field from any item,
 * returning `EXTRA_PROCESS_TEXT` in-place (or copying via [DernClipboard]
 * with sensitive auto-clear when the caller marks the selection read-only).
 */
class ProcessTextActivity : FragmentActivity() {
    private lateinit var app: DernApplication
    private lateinit var client: DernClient
    private lateinit var scaffold: SheetScaffold
    private var readOnly = false
    private var currentQuery = ""
    private var callerPackage: String? = null
    private var callerCerts: List<String> = emptyList()
    private var seenEpoch = 0L
    private var allItems: List<ManualItemEntry>? = null
    private var showingFieldPicker = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        hardenSheetWindow()

        if (intent?.action != Intent.ACTION_PROCESS_TEXT) {
            setResult(Activity.RESULT_CANCELED)
            finish()
            return
        }

        readOnly = intent.getBooleanExtra(Intent.EXTRA_PROCESS_TEXT_READONLY, false)
        currentQuery = sanitizeProcessTextQuery(intent.getCharSequenceExtra(Intent.EXTRA_PROCESS_TEXT))
        callerPackage = callingPackage
        callerCerts = TrustedBrowsers.apkCertSha256s(this, callerPackage)

        app = application as DernApplication
        app.checkAutoLockDeadline()
        client = app.client
        seenEpoch = app.lockEpoch.value

        setResult(Activity.RESULT_CANCELED)
        scaffold = SheetScaffold(this, onCancel = ::finish)
        setContentView(scaffold.root)

        onBackPressedDispatcher.addCallback(
            this,
            object : OnBackPressedCallback(true) {
                override fun handleOnBackPressed() {
                    if (showingFieldPicker) {
                        showItemChooser(allItems.orEmpty())
                    } else {
                        finish()
                    }
                }
            },
        )

        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                app.lockEpoch.collect { epoch ->
                    if (epoch != seenEpoch) {
                        seenEpoch = epoch
                        allItems = null
                        showingFieldPicker = false
                        showUnlock()
                    }
                }
            }
        }

        lifecycleScope.launch {
            val isUnlocked = client.status() == DeviceStatus.UNLOCKED
            if (!isUnlocked) {
                showUnlock()
            } else {
                loadItemsAndShowChooser()
            }
        }
    }

    override fun onStart() {
        super.onStart()
        if (app.checkAutoLockDeadline()) {
            allItems = null
            showingFieldPicker = false
            showUnlock()
        }
    }

    private fun showUnlock() {
        showingFieldPicker = false
        val pkg = callerPackage
        val reason = if (!pkg.isNullOrBlank()) {
            if (readOnly) {
                "To copy a field from Dern for $pkg"
            } else {
                "To replace selected text in $pkg"
            }
        } else {
            if (readOnly) {
                "To copy a field from Dern"
            } else {
                "To replace selected text"
            }
        }
        renderUnlockSheet(
            scaffold = scaffold,
            app = app,
            client = client,
            scope = lifecycleScope,
            reason = reason,
            // Any app can open this sheet, so never start the biometric
            // prompt until the user asks for it.
            promptAutomatically = false,
        ) {
            lifecycleScope.launch { loadItemsAndShowChooser() }
        }
    }

    private suspend fun loadItemsAndShowChooser() {
        scaffold.showLoading()
        try {
            val items = LoginIndex.allItems(client)
            allItems = items
            showItemChooser(items)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            scaffold.setQuiet(false)
            scaffold.setError(messageOf(e))
            scaffold.content.removeAllViews()
        }
    }

    private fun showItemChooser(items: List<ManualItemEntry>) {
        showingFieldPicker = false
        val colors = scaffold.colors
        scaffold.setError(null)
        scaffold.showContent { container ->
            container.addView(
                titleText(
                    this,
                    colors,
                    if (readOnly) "Copy from Dern" else "Replace with Dern",
                ),
            )

            val modeBox = infoCard(this, colors)
            callerPackage?.takeIf { it.isNotBlank() }?.let { pkg ->
                modeBox.addView(
                    TextView(this).apply {
                        text = "App: $pkg"
                        setTextColor(colors.onSurfaceVariant)
                        setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                        typeface = Typeface.MONOSPACE
                    },
                )
            }
            modeBox.addView(
                TextView(this).apply {
                    text = if (readOnly) {
                        "Selected text is read-only — picking a field copies it securely (clears in 60s)."
                    } else {
                        "Replaces selected text directly without using the clipboard."
                    }
                    setTextColor(colors.onSurfaceVariant)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                },
            )
            container.addView(modeBox)

            val listContainer = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(0, dp(this@ProcessTextActivity, 4), 0, 0)
            }

            lateinit var searchInput: InputFieldHandle
            fun renderList() {
                listContainer.removeAllViews()
                val shown = items.filter { entry ->
                    matchesSearchQuery(
                        currentQuery,
                        entry.name,
                        entry.kind,
                        entry.vaultName,
                        entry.searchHint,
                        *entry.tags.toTypedArray(),
                    )
                }
                if (shown.isEmpty()) {
                    listContainer.addView(
                        subtitleText(
                            this,
                            colors,
                            if (currentQuery.isBlank()) {
                                "No items found in your vaults."
                            } else {
                                "No matching items for \"${currentQuery.trim()}\"."
                            },
                        ),
                    )
                    if (currentQuery.isNotBlank()) {
                        listContainer.addView(
                            outlinedButton(this, colors, "Show all items") {
                                currentQuery = ""
                                searchInput.editText.setText("")
                            },
                        )
                    }
                } else {
                    shown.forEach { entry ->
                        listContainer.addView(
                            buildListRowView(
                                context = this,
                                colors = colors,
                                title = entry.name,
                                subtitle = listOfNotNull(
                                    entry.kind.removePrefix("#"),
                                    entry.subtitle,
                                    entry.vaultName,
                                ).joinToString(" · "),
                                leading = itemAvatar(this, colors, entry.name),
                            ) {
                                openItem(entry)
                            },
                        )
                    }
                }
            }

            searchInput = labeledInput(
                context = this,
                colors = colors,
                label = "Search",
                initialValue = currentQuery,
                hint = "Search items",
                onChanged = {
                    currentQuery = it
                    renderList()
                },
            )
            searchInput.editText.setSelection(searchInput.editText.text?.length ?: 0)
            container.addView(searchInput.container)
            container.addView(listContainer)
            renderList()
        }
    }

    private fun openItem(entry: ManualItemEntry) {
        scaffold.showLoading()
        lifecycleScope.launch {
            try {
                val choices = client.autofillFields(entry.vault, entry.name)
                // Values are returned to the calling app, which is untrusted:
                // an item saved for another app needs a confirmation before a
                // secret leaves.
                val matchesCaller = fitsFillTarget(client, entry.vault, entry.name, null, null, callerPackage, callerCerts)
                showFieldPicker(entry, choices, matchesCaller)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                scaffold.setQuiet(false)
                scaffold.setError(messageOf(e))
                showItemChooser(allItems.orEmpty())
            }
        }
    }

    private fun showFieldPicker(entry: ManualItemEntry, choices: List<FillFieldChoice>, matchesCaller: Boolean) {
        showingFieldPicker = true
        val colors = scaffold.colors
        scaffold.setError(null)
        scaffold.showContent { container ->
            container.addView(titleText(this, colors, entry.name))
            container.addView(
                subtitleText(
                    this,
                    colors,
                    if (readOnly) {
                        "Choose a field to copy (${entry.kind.removePrefix("#")})"
                    } else {
                        "Choose a field to insert (${entry.kind.removePrefix("#")})"
                    },
                ),
            )
            callerPackage?.takeIf { it.isNotBlank() }?.let { pkg ->
                val targetBox = infoCard(this, colors)
                targetBox.addView(
                    TextView(this).apply {
                        text = "App: $pkg"
                        setTextColor(colors.onSurfaceVariant)
                        setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                        typeface = Typeface.MONOSPACE
                    },
                )
                container.addView(targetBox)
            }
            if (choices.isEmpty()) {
                container.addView(subtitleText(this, colors, "This item has no text fields to insert."))
            } else {
                choices.forEach { choice ->
                    container.addView(
                        buildListRowView(
                            context = this,
                            colors = colors,
                            title = choice.label,
                            subtitle = choice.preview,
                            leading = null,
                        ) {
                            // Read-only mode copies to the clipboard, which the
                            // caller can read as soon as this sheet closes, and
                            // the caller sets that flag itself: confirm in both.
                            if (choice.sensitive && !matchesCaller) {
                                showingFieldPicker = false
                                renderSecretMismatchConfirm(
                                    scaffold = scaffold,
                                    itemName = entry.name,
                                    fieldLabel = choice.label,
                                    target = callerPackage?.takeIf { it.isNotBlank() } ?: "an unknown app",
                                    onFill = { deliverField(entry, choice, OverrideConfirmation.PROCESS_TEXT) },
                                    onBack = { showFieldPicker(entry, choices, matchesCaller) },
                                    confirmLabel = if (readOnly) "Copy anyway" else "Fill anyway",
                                )
                            } else {
                                deliverField(entry, choice, null)
                            }
                        },
                    )
                }
            }
            container.addView(
                outlinedButton(this, colors, "Back to items") {
                    showItemChooser(allItems.orEmpty())
                },
            )
        }
    }

    /**
     * Returns or copies the field [choice] of [entry]. Rust releases a secret
     * only when the item fits the calling app, or on [confirmation], which it
     * records.
     */
    private fun deliverField(entry: ManualItemEntry, choice: FillFieldChoice, confirmation: OverrideConfirmation?) {
        lifecycleScope.launch {
            val value = try {
                client.autofillFillField(entry.vault, entry.name, choice.id, callerTarget(), confirmation)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                scaffold.setQuiet(false)
                scaffold.setError(messageOf(e))
                return@launch
            }
            deliverValue(entry.name, choice, value)
        }
    }

    /** The app that asked, when Android named it; process-text from an unnamed app has no target. */
    private fun callerTarget(): AutofillTarget? =
        callerPackage?.takeIf { it.isNotBlank() }?.let { fillTarget(null, null, it, callerCerts) }

    private fun deliverValue(itemName: String, choice: FillFieldChoice, value: String) {
        if (!readOnly) {
            setResult(
                Activity.RESULT_OK,
                Intent().putExtra(Intent.EXTRA_PROCESS_TEXT, value),
            )
            finish()
        } else {
            DernClipboard.copy(
                context = this,
                value = value,
                sensitive = choice.sensitive,
                label = "$itemName · ${choice.label}",
                showPreTiramisuToast = true,
            )
            Toast.makeText(
                this,
                if (choice.sensitive) "Copied (clears in 60s)" else "Copied to clipboard",
                Toast.LENGTH_SHORT,
            ).show()
            setResult(Activity.RESULT_CANCELED)
            finish()
        }
    }
}
