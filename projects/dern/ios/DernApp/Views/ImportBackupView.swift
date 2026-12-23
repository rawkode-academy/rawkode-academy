import DernKit
import SwiftUI
import UniformTypeIdentifiers

private struct ImportFormatOption: Identifiable, Hashable {
    let format: ImportSourceFormat
    let title: String
    let needsPassword: Bool
    let supportsKeyfile: Bool
    var id: String { title }
}

private let importFormats: [ImportFormatOption] = [
    ImportFormatOption(format: .dernBackup, title: "Dern Encrypted Backup (.dern-backup)", needsPassword: true, supportsKeyfile: false),
    ImportFormatOption(format: .onePassword1Pux, title: "1Password Archive (.1pux)", needsPassword: false, supportsKeyfile: false),
    ImportFormatOption(format: .onePasswordCsv, title: "1Password CSV", needsPassword: false, supportsKeyfile: false),
    ImportFormatOption(format: .bitwardenJson, title: "Bitwarden / Vaultwarden JSON", needsPassword: false, supportsKeyfile: false),
    ImportFormatOption(format: .bitwardenCsv, title: "Bitwarden CSV", needsPassword: false, supportsKeyfile: false),
    ImportFormatOption(format: .keePassKdbx, title: "KeePass Database (.kdbx)", needsPassword: true, supportsKeyfile: true),
    ImportFormatOption(format: .applePasswordsCsv, title: "Apple Passwords CSV", needsPassword: false, supportsKeyfile: false),
    ImportFormatOption(format: .browserAutoCsv, title: "Chrome / Edge / Firefox CSV", needsPassword: false, supportsKeyfile: false),
    ImportFormatOption(format: .fidoCxf, title: "FIDO CXF Passkeys (.json)", needsPassword: false, supportsKeyfile: false),
    ImportFormatOption(format: .dotEnv, title: "Developer .env", needsPassword: false, supportsKeyfile: false),
    ImportFormatOption(format: .jsonSecrets, title: "Developer JSON Secrets", needsPassword: false, supportsKeyfile: false),
]

/// Where a vault in the import file goes, as its picker holds it.
private enum ImportTarget: Hashable {
    case undecided
    case newVault
    case existing(String)
}

struct ImportBackupView: View {
    @Bindable var model: DernAppModel

    @State private var selectedFormat = importFormats[0]
    @State private var pickedData: Data?
    @State private var pickedFileName: String?
    @State private var inspectedHeader: DernBackupHeaderInfo?
    @State private var keyfileData: Data?
    @State private var keyfileName: String?
    @State private var sourcePassword = ""
    @State private var defaultVaultName = "Personal"
    /// Where each vault in the file goes, by its name there.
    @State private var importTargets: [String: ImportTarget] = [:]
    @State private var duplicatePolicy: ImportDuplicatePolicy = .createConflictCopy
    @State private var sharedNewVaults = false
    @State private var continueOnError = false

    @State private var pickingMainFile = false
    @State private var pickingKeyfile = false

    @State private var backupExportPassword = ""
    @State private var backupExportConfirm = ""
    @State private var backupReauthPassphrase = ""
    @State private var exportedBackupData: Data?
    @State private var exportingBackupFile = false
    /// Why the last backup may be missing items.
    @State private var backupWarnings: [String] = []

    /// The backup password is chosen here, so exporting needs the current
    /// unlock secret: this passphrase, or Face ID for a Secure Enclave key.
    private var backupNeedsPassphrase: Bool {
        model.unlockMethod != .deviceKey
    }

    @State private var sensitiveExportFormat = "csv"
    @State private var acknowledgePlaintextRisk = false
    /// Off by default so a CSV export neutralises spreadsheet formulas.
    @State private var exactCsvExport = false
    @State private var sensitiveExportData: Data?
    @State private var exportingSensitiveFile = false
    @State private var showingPassphrasePrompt = false
    @State private var reauthPassphrase = ""

    /// The destination of every vault in the file, or none until all are chosen.
    private func destinations(for preview: ImportPreviewInfo) -> [ImportDestinationChoice] {
        let choices = preview.sourceVaults.compactMap { source -> ImportDestinationChoice? in
            switch importTargets[source.name] ?? .undecided {
            case .undecided: nil
            case .newVault: ImportDestinationChoice(sourceVault: source.name, existingVault: nil)
            case .existing(let reference): ImportDestinationChoice(sourceVault: source.name, existingVault: reference)
            }
        }
        return choices.count == preview.sourceVaults.count ? choices : []
    }

    /// Chooses where `source` goes. Once every vault has a destination the dry
    /// run runs again, as the duplicates depend on it.
    private func choose(_ target: ImportTarget, for source: String, in preview: ImportPreviewInfo) {
        importTargets[source] = target
        let choices = destinations(for: preview)
        guard !choices.isEmpty, let data = pickedData else { return }
        Task {
            await model.previewImport(
                data: data,
                source: selectedFormat.format,
                password: sourcePassword.isEmpty ? nil : sourcePassword,
                keyfileBytes: keyfileData,
                defaultVaultName: defaultVaultName,
                destinations: choices
            )
        }
    }

    var body: some View {
        List {
            Section("Import Passwords, Passkeys & Backups") {
                Picker("Source Format", selection: $selectedFormat) {
                    ForEach(importFormats) { opt in
                        Text(opt.title).tag(opt)
                    }
                }
                Button {
                    pickingMainFile = true
                } label: {
                    Label(pickedFileName ?? "Choose Import File", systemImage: "doc.badge.plus")
                }

                if let header = inspectedHeader {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Archive: \(header.format) v\(header.version) (\(header.kdf) / \(header.cipher))")
                            .font(.caption.weight(.semibold))
                        if let did = header.accountDid {
                            Text("Account: \(did)")
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                        }
                        Text("Created: \(DernBridge.formatUnixSeconds(header.createdAt))")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                }

                if selectedFormat.needsPassword {
                    SecureField(
                        selectedFormat.format == .dernBackup ? "Backup Password" : "Database Password",
                        text: $sourcePassword
                    )
                }

                if selectedFormat.supportsKeyfile {
                    Button {
                        pickingKeyfile = true
                    } label: {
                        Label(keyfileName ?? "Attach Optional Keyfile", systemImage: "key.horizontal")
                    }
                }

                if selectedFormat.format == .dotEnv || selectedFormat.format == .jsonSecrets || selectedFormat.format == .fidoCxf {
                    TextField("Destination Vault", text: $defaultVaultName)
                }

                Button("Dry-Run Preview") {
                    guard let data = pickedData else { return }
                    importTargets = [:]
                    Task {
                        await model.previewImport(
                            data: data,
                            source: selectedFormat.format,
                            password: sourcePassword.isEmpty ? nil : sourcePassword,
                            keyfileBytes: keyfileData,
                            defaultVaultName: defaultVaultName
                        )
                    }
                }
                .buttonStyle(.borderedProminent)
                .disabled(pickedData == nil || model.busy)
            }

            if let preview = model.importPreview {
                Section("Dry-Run Preview (\(preview.sourceLabel))") {
                    LabeledContent("Total Items", value: "\(preview.totalItems)")
                    LabeledContent("Attachments", value: "\(preview.totalAttachments)")
                    LabeledContent("Passkeys", value: "\(preview.totalPasskeys)")
                    if preview.isPlaintextSource {
                        Label(preview.securityReminder, systemImage: "exclamationmark.triangle.fill")
                            .font(.caption)
                            .foregroundStyle(.orange)
                    }

                    if preview.asksDestination {
                        ForEach(preview.sourceVaults, id: \.name) { source in
                            Picker(
                                "Import \(source.name) (\(source.itemCount) items) into",
                                selection: Binding(
                                    get: { importTargets[source.name] ?? .undecided },
                                    set: { choose($0, for: source.name, in: preview) }
                                )
                            ) {
                                Text("Choose a vault").tag(ImportTarget.undecided)
                                Text("A new vault").tag(ImportTarget.newVault)
                                ForEach(preview.targetVaults, id: \.reference) { vault in
                                    Text(
                                        vault.reference == source.previousVault
                                            ? "\(vault.name) (imported here before)"
                                            : vault.name
                                    )
                                    .tag(ImportTarget.existing(vault.reference))
                                }
                            }
                            .disabled(model.busy)
                        }
                    }

                    ForEach(preview.plannedVaults, id: \.name) { vault in
                        VStack(alignment: .leading, spacing: 2) {
                            Text(vault.name)
                                .font(.subheadline.weight(.semibold))
                            Text("\(vault.itemCount) items · \(vault.passkeyCount) passkeys · \(vault.attachmentCount) files")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }

                    // Each may be something the import would leave out.
                    ForEach(Array(preview.warnings.enumerated()), id: \.offset) { _, w in
                        Label(w.message, systemImage: "exclamationmark.triangle.fill")
                            .font(.caption2)
                            .foregroundStyle(.orange)
                    }

                    if !preview.conflicts.isEmpty {
                        Text("\(preview.conflicts.count) duplicate conflict(s) detected:")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.orange)
                        ForEach(Array(preview.conflicts.prefix(8).enumerated()), id: \.offset) { _, c in
                            Text("• \(c.importedName) -> \(c.existingName) (\(c.reason))")
                                .font(.caption2)
                        }
                    }

                    Picker("Duplicates", selection: $duplicatePolicy) {
                        Text("Merge").tag(ImportDuplicatePolicy.merge)
                        Text("Skip").tag(ImportDuplicatePolicy.skip)
                        Text("Keep Copy").tag(ImportDuplicatePolicy.createConflictCopy)
                        Text("Overwrite").tag(ImportDuplicatePolicy.overwrite)
                    }
                    Toggle("Allow sharing on newly created vaults", isOn: $sharedNewVaults)
                    Toggle("Skip malformed items instead of aborting", isOn: $continueOnError)

                    Button("Apply Import") {
                        guard let data = pickedData else { return }
                        Task {
                            await model.applyImport(
                                data: data,
                                source: selectedFormat.format,
                                password: sourcePassword.isEmpty ? nil : sourcePassword,
                                keyfileBytes: keyfileData,
                                defaultVaultName: defaultVaultName,
                                duplicatePolicy: duplicatePolicy,
                                sharedNewVaults: sharedNewVaults,
                                continueOnItemError: continueOnError,
                                destinations: preview.asksDestination ? destinations(for: preview) : []
                            )
                        }
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(model.busy || (preview.asksDestination && destinations(for: preview).isEmpty))
                }
            }

            if let result = model.importApplyResult {
                Section("Last Import Summary") {
                    Text("Written: \(result.writtenItems), Merged: \(result.mergedItems), Skipped: \(result.skippedItems), Passkeys: \(result.importedPasskeys), Attachments: \(result.uploadedAttachments)")
                        .font(.subheadline)
                    if !result.warnings.isEmpty {
                        ForEach(Array(result.warnings.enumerated()), id: \.offset) { _, w in
                            Text("• \(w.message)")
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                        }
                    }
                }
            }

            Section("Encrypted Backup (.dern-backup)") {
                Text("Exports all vaults, CUE configs, passkeys, and file attachments sealed with Argon2id + XChaCha20-Poly1305.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                SecureField("Backup Password (min 8 chars)", text: $backupExportPassword)
                SecureField("Confirm Backup Password", text: $backupExportConfirm)
                if backupNeedsPassphrase {
                    SecureField("Current Local Passphrase", text: $backupReauthPassphrase)
                }
                Button {
                    let reauth = backupNeedsPassphrase ? backupReauthPassphrase : nil
                    backupReauthPassphrase = ""
                    Task {
                        backupWarnings = []
                        if let backup = await model.exportDernBackup(password: backupExportPassword, passphrase: reauth) {
                            exportedBackupData = backup.contents
                            backupWarnings = backup.warnings
                            exportingBackupFile = true
                            backupExportPassword = ""
                            backupExportConfirm = ""
                        }
                    }
                } label: {
                    Label("Export Encrypted .dern-backup", systemImage: "lock.doc.fill")
                }
                .disabled(
                    backupExportPassword.count < 8
                        || backupExportPassword != backupExportConfirm
                        || (backupNeedsPassphrase && backupReauthPassphrase.isEmpty)
                        || model.busy
                )
                if !backupWarnings.isEmpty {
                    Label("This backup may be missing items", systemImage: "exclamationmark.triangle.fill")
                        .foregroundStyle(.orange)
                    ForEach(Array(backupWarnings.enumerated()), id: \.offset) { _, warning in
                        Text("• \(warning)")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                }
            }

            Section("Unencrypted Plaintext & Passkey Export (Dangerous)") {
                Picker("Format", selection: $sensitiveExportFormat) {
                    Text("CSV").tag("csv")
                    Text("JSON").tag("json")
                    Text("Passkeys (CXF)").tag("cxf")
                }
                .pickerStyle(.segmented)
                if sensitiveExportFormat == "csv" {
                    Toggle("Exact values for another password manager (never open the file in a spreadsheet)", isOn: $exactCsvExport)
                }
                Toggle("I understand this export exposes unencrypted secrets or passkey private keys on disk.", isOn: $acknowledgePlaintextRisk)
                Button("Authenticate & Export", role: .destructive) {
                    if model.unlockMethod == .deviceKey {
                        Task { await runSensitiveExport(passphrase: nil) }
                    } else {
                        reauthPassphrase = ""
                        showingPassphrasePrompt = true
                    }
                }
                .disabled(!acknowledgePlaintextRisk || model.busy)
            }
        }
        .navigationTitle("Import & Backup")
        .sheet(isPresented: $showingPassphrasePrompt) {
            NavigationStack {
                Form {
                    Section {
                        Text("Enter your local unlock passphrase to authorize this unencrypted export.")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                        SecureField("Local Passphrase", text: $reauthPassphrase)
                    }
                }
                .navigationTitle("Re-Authenticate Export")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Cancel") {
                            reauthPassphrase = ""
                            showingPassphrasePrompt = false
                        }
                    }
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Export", role: .destructive) {
                            let entered = reauthPassphrase
                            reauthPassphrase = ""
                            showingPassphrasePrompt = false
                            Task { await runSensitiveExport(passphrase: entered) }
                        }
                        .disabled(reauthPassphrase.isEmpty || model.busy)
                    }
                }
            }
        }
        .fileImporter(
            isPresented: $pickingMainFile,
            allowedContentTypes: [.item]
        ) { res in
            guard case .success(let url) = res else { return }
            let access = url.startAccessingSecurityScopedResource()
            defer { if access { url.stopAccessingSecurityScopedResource() } }
            guard let bytes = try? Data(contentsOf: url) else { return }
            pickedData = bytes
            pickedFileName = url.lastPathComponent
            model.importPreview = nil
            inspectedHeader = selectedFormat.format == .dernBackup ? model.inspectBackupHeader(bytes: bytes) : nil
        }
        .fileImporter(
            isPresented: $pickingKeyfile,
            allowedContentTypes: [.item]
        ) { res in
            guard case .success(let url) = res else { return }
            let access = url.startAccessingSecurityScopedResource()
            defer { if access { url.stopAccessingSecurityScopedResource() } }
            if let bytes = try? Data(contentsOf: url) {
                keyfileData = bytes
                keyfileName = url.lastPathComponent
            }
        }
        .fileExporter(
            isPresented: $exportingBackupFile,
            document: BinaryFileDocument(data: exportedBackupData ?? Data()),
            contentType: .data,
            defaultFilename: "dern-backup-\(Int(Date().timeIntervalSince1970)).dern-backup"
        ) { _ in
            exportedBackupData = nil
        }
        .fileExporter(
            isPresented: $exportingSensitiveFile,
            document: BinaryFileDocument(data: sensitiveExportData ?? Data()),
            contentType: sensitiveExportFormat == "csv" ? .commaSeparatedText : .json,
            defaultFilename: sensitiveExportFormat == "cxf" ? "dern-passkeys.cxf.json" : "dern-export.\(sensitiveExportFormat)"
        ) { _ in
            sensitiveExportData = nil
        }
    }

    private func runSensitiveExport(passphrase: String?) async {
        if sensitiveExportFormat == "cxf" {
            if let cxf = await model.exportPasskeysCxfAfterReauth(
                vault: nil,
                passphrase: passphrase,
                acknowledgedRisk: acknowledgePlaintextRisk
            ) {
                sensitiveExportData = Data(cxf.utf8)
                exportingSensitiveFile = true
            }
        } else if let res = await model.exportPlaintextAfterReauth(
            format: sensitiveExportFormat,
            passphrase: passphrase,
            acknowledgedRisk: acknowledgePlaintextRisk,
            exactCsv: exactCsvExport
        ) {
            sensitiveExportData = Data(res.contents.utf8)
            exportingSensitiveFile = true
        }
    }
}
