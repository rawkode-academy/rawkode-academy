import DernKit
import SwiftUI

private let autoLockOptions: [(String, TimeInterval)] = [
    ("Immediately", 0),
    ("1 minute", 60),
    ("5 minutes", 300),
    ("15 minutes", 900),
]

struct AccountAndDevicesView: View {
    @Bindable var model: DernAppModel
    @State private var showingAddDevice = false
    @State private var showingSwitchProtection = false
    @State private var replacingPasskeys = false
    @State private var revokingDevice: DeviceSummary?
    @State private var pendingPolicyChange: (timeout: TimeInterval, lockOnBackground: Bool)?
    @State private var policyReauthPassphrase = ""

    var body: some View {
        List {
            Section("Active Account") {
                if let acct = model.account {
                    LabeledContent("DID", value: acct.did)
                    LabeledContent("Device", value: "\(acct.deviceName) (\(acct.deviceId))")
                }
                if let anchor = model.trustAnchor {
                    let fp = anchor.split(separator: "#").last.map(String.init) ?? anchor
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Root Key Fingerprint")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.secondary)
                        Text(DernBridge.groupFingerprint(fp))
                            .font(.system(.caption, design: .monospaced))
                            .textSelection(.enabled)
                        Button {
                            AppClipboard.manager.copy(anchor, sensitive: false)
                            model.noticeMessage = "Copied Trust Anchor"
                        } label: {
                            Label("Copy Trust Anchor", systemImage: "doc.on.doc")
                        }
                        .buttonStyle(.bordered)
                    }
                }
                Button {
                    model.reauthorizeSession()
                } label: {
                    Label("Refresh PDS OAuth Session", systemImage: "arrow.clockwise.circle")
                }
            }

            RecoveryPasskeySection(model: model, replacingAll: $replacingPasskeys)
                .id(model.account?.did)

            if model.accounts.count > 1 {
                Section("Switch Account") {
                    ForEach(model.accounts, id: \.did) { profile in
                        Button {
                            if !profile.active {
                                Task { await model.switchAccount(did: profile.did) }
                            }
                        } label: {
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(profile.label)
                                        .font(.headline)
                                    Text(profile.handle ?? profile.did)
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                }
                                Spacer()
                                if profile.active {
                                    Image(systemName: "checkmark.circle.fill")
                                        .foregroundStyle(.tint)
                                }
                            }
                        }
                        .buttonStyle(.plain)
                    }
                }
            }

            Section("AutoFill & Passkeys") {
                HStack {
                    Label(
                        model.autoFillEnabled ? "Dern AutoFill Enabled" : "Enable Dern in Settings",
                        systemImage: model.autoFillEnabled ? "checkmark.shield.fill" : "exclamationmark.shield"
                    )
                    .foregroundStyle(model.autoFillEnabled ? .green : .orange)
                    Spacer()
                }
                Text("Settings -> General -> AutoFill & Passwords -> Turn on Dern for system passwords, passkeys, and TOTP codes.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                if let lastSync = model.sessionPolicy.lastCredentialSyncUnix {
                    Text("Indexed \(model.sessionPolicy.syncedPasswordCount) logins, \(model.sessionPolicy.syncedPasskeyCount) passkeys, \(model.sessionPolicy.syncedTotpCount) OTPs · \(DernBridge.formatUnixSeconds(UInt64(lastSync)))")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }
                Button {
                    Task {
                        await model.refreshAutoFillState()
                        await model.refreshAutofillAndPasskeyCaches()
                        model.noticeMessage = "Refreshed AutoFill credential store"
                    }
                } label: {
                    Label("Sync AutoFill Index Now", systemImage: "arrow.triangle.2.circlepath")
                }
            }

            Section("Security & Auto-Lock") {
                LabeledContent(
                    "Unlock Protection",
                    value: model.unlockMethod == .deviceKey ? "Secure Enclave" : "Local Passphrase"
                )
                Button("Change Unlock Method") {
                    showingSwitchProtection = true
                }
                Picker(
                    "Auto-Lock Timeout",
                    selection: Binding(
                        get: { model.sessionPolicy.autoLockTimeoutSeconds },
                        set: { applyAutoLockChange(timeoutSeconds: $0, lockOnBackground: model.sessionPolicy.lockOnBackground) }
                    )
                ) {
                    ForEach(autoLockOptions, id: \.1) { opt in
                        Text(opt.0).tag(opt.1)
                    }
                }
                Toggle(
                    "Lock When Backgrounded",
                    isOn: Binding(
                        get: { model.sessionPolicy.lockOnBackground },
                        set: { applyAutoLockChange(timeoutSeconds: model.sessionPolicy.autoLockTimeoutSeconds, lockOnBackground: $0) }
                    )
                )
                Button("Lock Dern Now", role: .destructive) {
                    model.lockNow()
                }
            }

            Section("Enrolled Devices (\(model.devices.count))") {
                Button {
                    showingAddDevice = true
                } label: {
                    Label("Add Another Device", systemImage: "laptopcomputer.and.iphone")
                }
                ForEach(model.devices, id: \.id) { dev in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            HStack(spacing: 6) {
                                Text(dev.name + (dev.thisDevice ? " (this device)" : ""))
                                    .font(.headline)
                                if dev.revoked {
                                    Text("REVOKED")
                                        .font(.caption2.bold())
                                        .foregroundStyle(.red)
                                }
                            }
                            let vouched = dev.issuerName.map { "vouched by \($0)" } ?? "root-signed"
                            Text("\(dev.kind) · \(vouched)")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        Spacer()
                        if !dev.revoked {
                            Button("Revoke", role: .destructive) {
                                revokingDevice = dev
                                Task { await model.previewRevokeDevice(deviceId: dev.id) }
                            }
                            .buttonStyle(.bordered)
                        }
                    }
                }
            }

            Section("Tools") {
                NavigationLink {
                    OutboxAndConflictsView(model: model)
                } label: {
                    Label("Offline Outbox (\(model.pendingWrites.count))", systemImage: "icloud.slash")
                }
                NavigationLink {
                    TrashArchiveView(model: model)
                } label: {
                    Label("Trash & Archive", systemImage: "trash")
                }
            }

            Section("Danger Zone") {
                Text("Permanently removes Dern public records, owned vaults, and pairing spaces from your PDS, revokes this session, and wipes this iPhone's local keys if no other account remains.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Button(role: .destructive) {
                    Task { await model.previewPurgePds() }
                } label: {
                    HStack {
                        Label(
                            model.pdsPurgeLoading ? "Inspecting PDS..." : "Delete All Dern Data from PDS",
                            systemImage: "exclamationmark.triangle.fill"
                        )
                        Spacer()
                        if model.pdsPurgeLoading {
                            ProgressView()
                        }
                    }
                }
                .disabled(model.pdsPurgeLoading || model.busy)
            }
        }
        .navigationTitle("Account & Devices")
        .task {
            await model.refreshAccountMetadata()
            await model.refreshAutoFillState()
        }
        .sheet(isPresented: $showingAddDevice) {
            AddDeviceSheet(model: model)
        }
        .sheet(isPresented: $showingSwitchProtection) {
            ChangeProtectionSheet(model: model)
        }
        .alert("Confirm Auto-Lock Change", isPresented: Binding(
            get: { pendingPolicyChange != nil },
            set: { if !$0 { pendingPolicyChange = nil; policyReauthPassphrase = "" } }
        )) {
            SecureField("Current Local Passphrase", text: $policyReauthPassphrase)
            Button("Cancel", role: .cancel) {
                pendingPolicyChange = nil
                policyReauthPassphrase = ""
            }
            Button("Confirm") {
                guard let change = pendingPolicyChange else { return }
                let pw = policyReauthPassphrase
                pendingPolicyChange = nil
                policyReauthPassphrase = ""
                Task {
                    await model.updateAutoLockPolicy(
                        timeoutSeconds: change.timeout,
                        lockOnBackground: change.lockOnBackground,
                        currentPassphrase: pw
                    )
                }
            }
        } message: {
            Text("Enter your current local passphrase before loosening Auto-Lock.")
        }
        .confirmationDialog("Verify a current passkey, then replace ALL recovery credentials and rotate your vault keys.", isPresented: $replacingPasskeys, titleVisibility: .visible) {
            Button("Register two independent passkeys") { Task { await model.replaceRecoveryCredentials(count: 2) } }
            Button("Register one passkey", role: .destructive) { Task { await model.replaceRecoveryCredentials(count: 1) } }
        }
        .sheet(isPresented: Binding(
            get: { model.pdsPurgePreview != nil && !model.pdsPurgeFromSignIn },
            set: { if !$0 { model.clearPdsPurgeState() } }
        )) {
            if let preview = model.pdsPurgePreview {
                PdsPurgeConfirmSheet(
                    summary: preview,
                    wipeLocal: true,
                    asksForPassphrase: model.unlockMethod != .deviceKey,
                    busy: model.busy,
                    onConfirm: { did, passphrase in
                        Task { await model.purgePdsAndReset(confirmDid: did, passphrase: passphrase) }
                    },
                    onDismiss: { model.clearPdsPurgeState() }
                )
            }
        }
        .sheet(item: Binding(
            get: { revokingDevice.map { RevokeSheetItem(device: $0) } },
            set: { if $0 == nil { revokingDevice = nil; model.revokePreview = nil } }
        )) { item in
            RevokeDeviceSheet(model: model, device: item.device)
        }
    }

    private func applyAutoLockChange(timeoutSeconds: TimeInterval, lockOnBackground: Bool) {
        if model.isLooseningAutoLockPolicy(timeoutSeconds: timeoutSeconds, lockOnBackground: lockOnBackground),
           model.unlockMethod == .passphrase {
            policyReauthPassphrase = ""
            pendingPolicyChange = (timeoutSeconds, lockOnBackground)
            return
        }
        Task {
            await model.updateAutoLockPolicy(timeoutSeconds: timeoutSeconds, lockOnBackground: lockOnBackground)
        }
    }
}

private struct RevokeSheetItem: Identifiable {
    let device: DeviceSummary
    var id: String { device.id }
}

private struct RecoveryPasskeySection: View {
    @Bindable var model: DernAppModel
    @Binding var replacingAll: Bool
    @State private var action: RecoveryAction?
    @State private var target: String?

    var body: some View {
        Section("Recovery passkeys") {
            if let current = model.recoveryPasskeys {
                Text("Any one passkey can recover your account. Test one to identify it.")
                    .font(.footnote)
                ForEach(current.handles, id: \.self) { handle in
                    Menu {
                        Button("Replace") { target = handle; action = .replace }
                        Button("Remove", role: .destructive) { target = handle; action = .remove }
                            .disabled(current.handles.count <= 1)
                    } label: {
                        HStack {
                            Text("Passkey \(handle.prefix(10))")
                            Spacer()
                            if handle == model.testedRecoveryHandle {
                                Label("Verified", systemImage: "checkmark.circle")
                            }
                            Image(systemName: "ellipsis.circle")
                        }
                    }
                }
                Button("Add passkey") { target = nil; action = .add }
                    .disabled(current.handles.count >= 8)
                Button("Test passkey") {
                    Task { await model.managePasskey(.test, revision: current.revision, target: nil) }
                }
            }
            Button(model.recoveryPasskeys == nil ? "Manage recovery passkeys" : "Reload passkeys") {
                Task { await model.loadRecoveryPasskeys() }
            }
            Button("Replace all recovery passkeys", role: .destructive) { replacingAll = true }
        }
        .disabled(model.busy)
        .confirmationDialog(
            target.map { "\(action == .remove ? "Remove" : "Replace") passkey \($0.prefix(10))?" }
                ?? "Add a recovery passkey?",
            isPresented: Binding(get: { action != nil }, set: { if !$0 { action = nil } }),
            titleVisibility: .visible,
            presenting: action
        ) { choice in
            if let current = model.recoveryPasskeys {
                Button("Continue", role: choice == .add ? nil : .destructive) {
                    let selected = target
                    Task { await model.managePasskey(choice, revision: current.revision, target: selected) }
                }
            }
            Button("Cancel", role: .cancel) {}
        } message: { choice in
            if choice == .add {
                Text("Verify a current passkey, then save and verify an independent one. Either can recover your account.")
            } else {
                let verify = model.recoveryPasskeys?.handles.count == 1
                    ? "Verify your current passkey." : "Verify each passkey you are keeping once, in any order."
                let enrol = choice == .replace ? " Save and verify a replacement." : ""
                Text("\(verify)\(enrol) Account and vault keys will rotate. Old copies may remain readable. Revoke lost devices separately.")
            }
        }
    }
}

private struct AddDeviceSheet: View {
    @Bindable var model: DernAppModel
    @Environment(\.dismiss) private var dismiss
    @State private var showingScanner = false

    var body: some View {
        NavigationStack {
            VStack(spacing: 18) {
                let state = model.addDeviceState
                if let added = state.addedDevice {
                    Image(systemName: "checkmark.circle.fill")
                        .font(.system(size: 44))
                        .foregroundStyle(.green)
                    Text("Added \(added.name)")
                        .font(.title3.bold())
                    Text("This iPhone vouched for it. Revoking this iPhone later also revokes \(added.name).")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                    Button("Done") {
                        model.cancelAddDevice()
                        dismiss()
                    }
                    .buttonStyle(.borderedProminent)
                } else if let code = state.pairingCode {
                    Text("\(state.peerName ?? "Device") (\(state.peerKind ?? "device")) wants to join")
                        .font(.headline)
                    Text("Pairing Code")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                    Text(code)
                        .font(.system(.largeTitle, design: .monospaced).bold())
                    Text("Approve only if the new device displays the exact same code.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                    HStack(spacing: 12) {
                        Button("Reject", role: .destructive) {
                            model.approveAddDevice(false)
                        }
                        .buttonStyle(.bordered)
                        Button("Codes Match, Approve") {
                            model.approveAddDevice(true)
                        }
                        .buttonStyle(.borderedProminent)
                    }
                } else if state.running {
                    if let ticket = state.ticket {
                        QRCodeView(payload: ticket)
                        Text("Run `dern device join --ticket -` on the new computer or scan on another phone.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .multilineTextAlignment(.center)
                        Button {
                            AppClipboard.manager.copy(ticket, sensitive: true)
                            model.noticeMessage = "Copied ticket (clears in 60s)"
                        } label: {
                            Label("Copy Ticket", systemImage: "doc.on.doc")
                        }
                        .buttonStyle(.bordered)
                    } else {
                        ProgressView("Waiting for new device...")
                    }
                } else {
                    Text("This iPhone can vouch for a new computer or phone.")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                    Button {
                        showingScanner = true
                    } label: {
                        Label("Scan New Device's Code", systemImage: "qrcode.viewfinder")
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.large)
                    Button {
                        model.startAddDevice(ticket: nil)
                    } label: {
                        Text("Show a Ticket for It to Scan Instead")
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(.bordered)
                }
                Spacer()
            }
            .padding(24)
            .navigationTitle("Add Device")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") {
                        model.cancelAddDevice()
                        dismiss()
                    }
                }
            }
            .sheet(isPresented: $showingScanner) {
                QRScannerSheet(
                    title: "Scan Device Ticket",
                    subtitle: "Scan the QR code from `dern device join` or another Dern app.",
                    placeholder: "dernpair:..."
                ) { raw in
                    raw.hasPrefix("dernpair:") ? .success(raw) : .failure(QRScanValidationError("Expected dernpair: ticket"))
                } onScanned: { ticket in
                    model.startAddDevice(ticket: ticket)
                }
            }
        }
    }
}

private struct ChangeProtectionSheet: View {
    @Bindable var model: DernAppModel
    @Environment(\.dismiss) private var dismiss
    @State private var useEnclave = true
    @State private var requireCurrentBiometry = false
    @State private var passphrase = ""
    @State private var confirm = ""
    @State private var currentPassphrase = ""

    /// A passphrase-sealed keyring needs its passphrase again before the
    /// unlock method changes; a Secure Enclave one asks for Face ID instead.
    private var needsCurrentPassphrase: Bool {
        model.unlockMethod != .deviceKey
    }

    var body: some View {
        NavigationStack {
            Form {
                if needsCurrentPassphrase {
                    Section("Current Passphrase") {
                        SecureField("Current Local Passphrase", text: $currentPassphrase)
                    }
                }
                if model.deviceAuthAvailable {
                    Picker("Protection", selection: $useEnclave) {
                        Text("Secure Enclave").tag(true)
                        Text("Local Passphrase").tag(false)
                    }
                    .pickerStyle(.segmented)
                }
                if model.deviceAuthAvailable && useEnclave {
                    if model.strongBiometryAvailable {
                        Toggle("Invalidate key if Face ID / Touch ID changes", isOn: $requireCurrentBiometry)
                    }
                } else {
                    SecureField("New Passphrase (min 8 chars)", text: $passphrase)
                    SecureField("Confirm Passphrase", text: $confirm)
                }
            }
            .navigationTitle("Unlock Method")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Apply") {
                        let current = needsCurrentPassphrase ? currentPassphrase : nil
                        currentPassphrase = ""
                        Task {
                            if model.deviceAuthAvailable && useEnclave {
                                await model.switchToSecureEnclave(
                                    requireCurrentBiometry: requireCurrentBiometry,
                                    currentPassphrase: current
                                )
                            } else {
                                await model.switchToPassphrase(passphrase, currentPassphrase: current)
                            }
                            dismiss()
                        }
                    }
                    .disabled(
                        (needsCurrentPassphrase && currentPassphrase.isEmpty)
                            || (!(model.deviceAuthAvailable && useEnclave) && (passphrase.count < 8 || passphrase != confirm))
                    )
                }
            }
            .onAppear {
                useEnclave = model.unlockMethod == .deviceKey && model.deviceAuthAvailable
                requireCurrentBiometry = model.sessionPolicy.requireCurrentBiometry && model.strongBiometryAvailable
            }
        }
    }
}

private struct RevokeDeviceSheet: View {
    @Bindable var model: DernAppModel
    let device: DeviceSummary
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                if let preview = model.revokePreview {
                    Section("Cascade Preview") {
                        if preview.wouldRevokeThisDevice {
                            Label("Warning: revoking this device also revokes the iPhone you are holding.", systemImage: "exclamationmark.triangle.fill")
                                .foregroundStyle(.red)
                        }
                        Text("\(preview.cascadeRevoked.count) device(s) will be revoked and all owned vault keys rotated.")
                            .font(.subheadline)
                        ForEach(preview.cascadeRevoked, id: \.id) { child in
                            Text("• \(child.name) (\(child.kind))")
                                .font(.caption)
                        }
                    }
                } else {
                    Section {
                        ProgressView("Computing cascade...")
                    }
                }

                Section("Root Authorization") {
                    Text("Verify your account passkey to revoke this device.")
                }

                Section {
                    Button("Revoke Device & Rotate Vault Keys", role: .destructive) {
                        Task {
                            await model.revokeWithPasskey(deviceId: device.id)
                            dismiss()
                        }
                    }
                    .disabled(model.busy)
                }
            }
            .navigationTitle("Revoke \(device.name)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
            }
        }
    }
}

struct PdsPurgeConfirmSheet: View {
    let summary: PdsPurgeSummary
    let wipeLocal: Bool
    /// Purging this device's account needs its current passphrase (a
    /// Secure Enclave key asks for Face ID / Touch ID instead).
    var asksForPassphrase = false
    let busy: Bool
    let onConfirm: (_ did: String, _ passphrase: String?) -> Void
    let onDismiss: () -> Void

    @State private var typedDid = ""
    @State private var passphrase = ""

    private var confirmationMatches: Bool {
        DernBridge.isDidConfirmationMatch(typedDid, expectedDid: summary.did)
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Label {
                        Text(
                            wipeLocal
                                ? "This permanently deletes your Dern public records, owned vaults, and pairing spaces from your PDS, revokes this session, and wipes this iPhone's local account keys."
                                : "This permanently deletes your Dern public records, owned vaults, and pairing spaces from your PDS so you can set up a fresh Dern account."
                        )
                        .font(.footnote)
                    } icon: {
                        Image(systemName: "exclamationmark.triangle.fill")
                            .foregroundStyle(.red)
                    }
                }

                Section("Account DID") {
                    Text(summary.did)
                        .font(.system(.footnote, design: .monospaced))
                        .textSelection(.enabled)
                }

                Section("PDS Inventory to Delete") {
                    LabeledContent("Public Dern records", value: "\(summary.publicRecordCount)")
                    LabeledContent("Owned vault spaces", value: "\(summary.ownedVaultSpaces.count)")
                    ForEach(summary.ownedVaultSpaces, id: \.self) { space in
                        Text(space)
                            .font(.system(.caption2, design: .monospaced))
                            .foregroundStyle(.secondary)
                    }
                    LabeledContent("Pairing spaces", value: "\(summary.pairingSpaces.count)")
                    LabeledContent("Own space records to delete", value: "\(summary.spaceRecordCount)")
                    LabeledContent("Shared vault spaces skipped", value: "\(summary.sharedVaultSpaces.count)")
                    if !summary.sharedVaultSpaces.isEmpty {
                        Text("Shared vaults owned by others stay intact; only your own records inside them are deleted.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }

                Section("Type Account DID to Confirm") {
                    TextField(summary.did, text: $typedDid)
                        .font(.system(.footnote, design: .monospaced))
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    if !typedDid.isEmpty && !confirmationMatches {
                        Text("DID does not match \(summary.did)")
                            .font(.caption)
                            .foregroundStyle(.red)
                    }
                    if asksForPassphrase {
                        SecureField("Current Local Passphrase", text: $passphrase)
                    }
                    Button("Delete All PDS Data", role: .destructive) {
                        let entered = asksForPassphrase ? passphrase : nil
                        passphrase = ""
                        onConfirm(typedDid.trimmingCharacters(in: .whitespacesAndNewlines), entered)
                    }
                    .disabled(!confirmationMatches || (asksForPassphrase && passphrase.isEmpty) || busy)
                }
            }
            .navigationTitle("Delete PDS Data?")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { onDismiss() }
                        .disabled(busy)
                }
            }
            .interactiveDismissDisabled(busy)
        }
    }
}
