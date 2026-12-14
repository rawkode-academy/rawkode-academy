import DernKit
import SwiftUI
import UniformTypeIdentifiers

private enum OnboardingRoute: Hashable {
    case createPasskeys
    case pair
    case recover
}

struct WelcomeAndOnboardingView: View {
    @Bindable var model: DernAppModel
    @State private var path: [OnboardingRoute] = []
    @State private var showingResetPds = false

    var body: some View {
        NavigationStack(path: $path) {
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    if let banner = model.pdsResetBanner {
                        PdsResetBannerView(message: banner) {
                            model.pdsResetBanner = nil
                        }
                    }

                    Image(systemName: "key.fill")
                        .font(.system(size: 40))
                        .foregroundStyle(.tint)
                        .frame(width: 76, height: 76)
                        .background(.tint.opacity(0.14), in: Circle())
                        .padding(.top, 12)

                    Text("Dern")
                        .font(.largeTitle.bold())

                    Text("Post-quantum, end-to-end encrypted secrets, passkeys, and identities on your atproto account.")
                        .font(.body)
                        .foregroundStyle(.secondary)

                    VStack(spacing: 12) {
                        Button {
                            model.pdsResetBanner = nil
                            path.append(.createPasskeys)
                        } label: {
                            Label("Create a New Dern Account", systemImage: "person.badge.plus")
                                .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.large)

                        Text("Protect your account with a passkey. A backup is optional.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, alignment: .leading)

                        Button {
                            model.pdsResetBanner = nil
                            path.append(.pair)
                        } label: {
                            Label("Pair With Another Device", systemImage: "qrcode.viewfinder")
                                .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(.bordered)
                        .controlSize(.large)

                        Button {
                            model.pdsResetBanner = nil
                            path.append(.recover)
                        } label: {
                            Label("Recover with a passkey", systemImage: "lifepreserver")
                                .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(.bordered)
                        .controlSize(.large)

                        Button(role: .destructive) {
                            showingResetPds = true
                        } label: {
                            Label("Reset Existing PDS Data", systemImage: "trash.slash")
                                .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(.bordered)
                        .controlSize(.large)
                    }
                    .padding(.top, 8)
                }
                .padding(24)
            }
            .navigationDestination(for: OnboardingRoute.self) { route in
                switch route {
                case .createPasskeys:
                    CreatePasskeysView(model: model)
                case .pair:
                    PairDeviceView(model: model)
                case .recover:
                    RecoverAccountView(model: model)
                }
            }
        }
        .sheet(isPresented: $showingResetPds, onDismiss: {
            model.clearPdsPurgeState()
        }) {
            ResetPdsDataSheet(model: model, initialHandle: "")
        }
        .sheet(isPresented: Binding(
            get: { model.setupProgress.active },
            set: { if !$0 { model.cancelSetup() } }
        )) {
            SetupProgressSheet(model: model)
        }
    }
}

private struct CreatePasskeysView: View {
    @Bindable var model: DernAppModel
    @State private var handle = ""
    @State private var deviceName = ""
    @State private var backup = false
    @State private var useSecureEnclave = true
    @State private var requireCurrentBiometry = false
    @State private var localPassphrase = ""
    @State private var confirmLocal = ""
    @State private var showingResetPds = false

    private var effectiveEnclave: Bool {
        model.deviceAuthAvailable && useSecureEnclave
    }

    private var ready: Bool {
        !handle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty &&
        !deviceName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty &&
        (effectiveEnclave || (localPassphrase.count >= 8 && localPassphrase == confirmLocal))
    }

    var body: some View {
        Form {
            if let banner = model.pdsResetBanner {
                Section {
                    PdsResetBannerView(message: banner) {
                        model.pdsResetBanner = nil
                    }
                }
            }
            Section {
                Text("Save a passkey and verify it with the same provider. Losing your only passkey can lock you out. For an optional backup, use a different provider.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
            Section("atproto Account") {
                TextField("Handle or DID (e.g. you.bsky.social)", text: $handle)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .keyboardType(.URL)
                TextField("Name of this device", text: $deviceName)
            }
            Toggle("Add a backup passkey (optional)", isOn: $backup)
            DeviceUnlockMethodSection(
                model: model,
                useSecureEnclave: $useSecureEnclave,
                requireCurrentBiometry: $requireCurrentBiometry,
                localPassphrase: $localPassphrase,
                confirmLocal: $confirmLocal
            )
            Section {
                Button("Sign In & Create Account") {
                    model.setupPasskeys(
                        handle: handle, credentials: backup ? 2 : 1,
                        deviceName: deviceName,
                        passphrase: effectiveEnclave ? nil : localPassphrase,
                        requireCurrentBiometry: requireCurrentBiometry
                    )
                }
                .disabled(!ready || model.setupProgress.active)
            }
            Section("Need to Start Fresh?") {
                Button("Reset Existing PDS Data", role: .destructive) {
                    showingResetPds = true
                }
                Text("Removes stale Dern records from a prior install on your PDS after OAuth verification and typed-DID confirmation.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        .navigationTitle("Create Account")
        .onAppear {
            if deviceName.isEmpty { deviceName = model.defaultDeviceName }
            useSecureEnclave = model.deviceAuthAvailable
        }
        .sheet(isPresented: $showingResetPds, onDismiss: {
            model.clearPdsPurgeState()
        }) {
            ResetPdsDataSheet(model: model, initialHandle: handle)
        }
    }
}

private struct PairDeviceView: View {
    @Bindable var model: DernAppModel
    @State private var handle = ""
    @State private var deviceName = ""
    @State private var ticket = ""
    @State private var showingScanner = false
    @State private var useSecureEnclave = true
    @State private var requireCurrentBiometry = false
    @State private var localPassphrase = ""
    @State private var confirmLocal = ""

    private var effectiveEnclave: Bool {
        model.deviceAuthAvailable && useSecureEnclave
    }

    private var ready: Bool {
        !handle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty &&
        !deviceName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty &&
        (effectiveEnclave || (localPassphrase.count >= 8 && localPassphrase == confirmLocal))
    }

    var body: some View {
        Form {
            Section("atproto Account") {
                TextField("Handle or DID", text: $handle)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .keyboardType(.URL)
                TextField("Name of this device", text: $deviceName)
            }
            Section("Pairing Ticket (Optional)") {
                Button {
                    showingScanner = true
                } label: {
                    Label(ticket.isEmpty ? "Scan Sponsor QR Code" : "Ticket Scanned ✓", systemImage: "qrcode.viewfinder")
                }
                Text("Or leave blank to display a QR ticket for your computer (`dern device add -`) or enrolled phone to scan.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            DeviceUnlockMethodSection(
                model: model,
                useSecureEnclave: $useSecureEnclave,
                requireCurrentBiometry: $requireCurrentBiometry,
                localPassphrase: $localPassphrase,
                confirmLocal: $confirmLocal
            )
            Section {
                Button("Sign In & Pair") {
                    model.pairDevice(
                        handle: handle,
                        deviceName: deviceName,
                        passphrase: effectiveEnclave ? nil : localPassphrase,
                        requireCurrentBiometry: requireCurrentBiometry,
                        ticket: ticket.isEmpty ? nil : ticket
                    )
                }
                .disabled(!ready || model.setupProgress.active)
            }
        }
        .navigationTitle("Pair Device")
        .onAppear {
            if deviceName.isEmpty { deviceName = model.defaultDeviceName }
            useSecureEnclave = model.deviceAuthAvailable
        }
        .sheet(isPresented: $showingScanner) {
            QRScannerSheet(
                title: "Scan Pairing Code",
                subtitle: "Point the camera at `dern device add` or another enrolled Dern device.",
                placeholder: "dernpair:..."
            ) { raw in
                if raw.hasPrefix("dernpair:") {
                    return .success(raw)
                }
                return .failure(QRScanValidationError("Expected a dernpair: pairing ticket"))
            } onScanned: { scanned in
                ticket = scanned
            }
        }
    }
}

private struct RecoverAccountView: View {
    @Bindable var model: DernAppModel
    @State private var handle = ""
    @State private var deviceName = ""
    @State private var useSecureEnclave = true
    @State private var requireCurrentBiometry = false
    @State private var localPassphrase = ""
    @State private var confirmLocal = ""

    private var effectiveEnclave: Bool {
        model.deviceAuthAvailable && useSecureEnclave
    }

    private var ready: Bool {
        !handle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty &&
        !deviceName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty &&
        (effectiveEnclave || (localPassphrase.count >= 8 && localPassphrase == confirmLocal))
    }

    var body: some View {
        Form {
            Section("atproto Account") {
                TextField("Handle or DID", text: $handle)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .keyboardType(.URL)
                TextField("Name of this device", text: $deviceName)
            }
            Text("Verify an enrolled passkey to recover this account.")
            DeviceUnlockMethodSection(
                model: model,
                useSecureEnclave: $useSecureEnclave,
                requireCurrentBiometry: $requireCurrentBiometry,
                localPassphrase: $localPassphrase,
                confirmLocal: $confirmLocal
            )
            Section {
                Button("Sign In & Recover") {
                    let passphrase = effectiveEnclave ? nil : localPassphrase
                    model.setupPasskeys(handle: handle, credentials: nil, deviceName: deviceName,
                                        passphrase: passphrase, requireCurrentBiometry: requireCurrentBiometry)
                }
                .disabled(!ready || model.setupProgress.active)
            }
        }
        .navigationTitle("Recover Account")
        .onAppear {
            if deviceName.isEmpty { deviceName = model.defaultDeviceName }
            useSecureEnclave = model.deviceAuthAvailable
        }
    }
}

private struct DeviceUnlockMethodSection: View {
    let model: DernAppModel
    @Binding var useSecureEnclave: Bool
    @Binding var requireCurrentBiometry: Bool
    @Binding var localPassphrase: String
    @Binding var confirmLocal: String

    var body: some View {
        Section("How to Unlock This iPhone") {
            if model.deviceAuthAvailable {
                Picker("Protection", selection: $useSecureEnclave) {
                    Text("Secure Enclave").tag(true)
                    Text("Passphrase").tag(false)
                }
                .pickerStyle(.segmented)
            }
            if model.deviceAuthAvailable && useSecureEnclave {
                Text("Dern seals a 256-bit protection key in the Secure Enclave (`kSecAttrAccessibleWhenUnlockedThisDeviceOnly`, never synced to iCloud).")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                if model.strongBiometryAvailable {
                    Toggle("Require re-pairing if Face ID / Touch ID changes", isOn: $requireCurrentBiometry)
                }
            } else {
                SecureField("Local Passphrase (min 8 chars)", text: $localPassphrase)
                SecureField("Passphrase Again", text: $confirmLocal)
                if !confirmLocal.isEmpty && confirmLocal != localPassphrase {
                    Text("Passphrases do not match")
                        .font(.caption)
                        .foregroundStyle(.red)
                }
            }
        }
    }
}

private struct SetupProgressSheet: View {
    @Bindable var model: DernAppModel

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 18) {
                    Text(model.setupProgress.message)
                        .font(.headline)
                        .multilineTextAlignment(.center)

                    if model.setupProgress.ticket == nil && model.setupProgress.pairingCode == nil {
                        ProgressView()
                            .controlSize(.large)
                    }

                    if let signInURL = model.setupProgress.signInURL,
                       model.setupProgress.ticket == nil && model.setupProgress.pairingCode == nil {
                        Button("Open Sign-In Page Again") {
                            model.oauthController.openAuthSession(urlString: signInURL)
                        }
                        .buttonStyle(.bordered)
                    }

                    if let ticket = model.setupProgress.ticket, model.setupProgress.pairingCode == nil {
                        QRCodeView(payload: ticket)
                        Text("Run `dern device add -` on an enrolled computer or scan this QR code on an enrolled phone.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .multilineTextAlignment(.center)
                        Button {
                            ClipboardManager.shared.copy(ticket, sensitive: true)
                        } label: {
                            Label("Copy Pairing Ticket", systemImage: "doc.on.doc")
                        }
                        .buttonStyle(.bordered)
                    }

                    if let code = model.setupProgress.pairingCode {
                        Text("Pairing Code")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.secondary)
                        Text(code)
                            .font(.system(.largeTitle, design: .monospaced).bold())
                        if model.setupProgress.awaitingApproval {
                            Text("Confirm this exact 8-digit code appears on your other device.")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .multilineTextAlignment(.center)
                            HStack(spacing: 12) {
                                Button("Reject", role: .destructive) {
                                    model.approveJoinerPairingCode(false)
                                }
                                .buttonStyle(.bordered)
                                Button("Codes Match, Approve") {
                                    model.approveJoinerPairingCode(true)
                                }
                                .buttonStyle(.borderedProminent)
                            }
                        } else {
                            ProgressView()
                        }
                    }
                }
                .padding(24)
            }
            .navigationTitle("Setting Up")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel", role: .cancel) { model.cancelSetup() }
                }
            }
            .interactiveDismissDisabled()
        }
    }
}

struct BinaryFileDocument: FileDocument {
    static var readableContentTypes: [UTType] { [.data, .pdf, .json, .commaSeparatedText, .plainText] }
    static var writableContentTypes: [UTType] { [.data, .pdf, .json, .commaSeparatedText, .plainText] }
    var data: Data

    init(data: Data) {
        self.data = data
    }

    init(configuration: ReadConfiguration) throws {
        self.data = configuration.file.regularFileContents ?? Data()
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: data)
    }
}

struct PdsResetBannerView: View {
    let message: String
    let onDismiss: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: "checkmark.circle.fill")
                .foregroundStyle(.green)
            Text(message)
                .font(.caption)
                .foregroundStyle(.primary)
            Spacer()
            Button {
                onDismiss()
            } label: {
                Image(systemName: "xmark")
                    .font(.caption.bold())
            }
            .buttonStyle(.plain)
        }
        .padding(12)
        .background(.thinMaterial, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }
}

struct ResetPdsDataSheet: View {
    @Bindable var model: DernAppModel
    let initialHandle: String
    @Environment(\.dismiss) private var dismiss
    @State private var handle = ""

    var body: some View {
        Group {
            if let preview = model.pdsPurgePreview, model.pdsPurgeFromSignIn {
                PdsPurgeConfirmSheet(
                    summary: preview,
                    wipeLocal: false,
                    busy: model.busy,
                    onConfirm: { did, _ in
                        model.purgePdsWithSignIn(confirmDid: did)
                    },
                    onDismiss: {
                        model.clearPdsPurgeState()
                        dismiss()
                    }
                )
            } else {
                NavigationStack {
                    Form {
                        Section {
                            Text("If this atproto account already holds Dern records from a prior installation or lost passkeys, sign in with OAuth to inspect and remove them before creating a fresh Dern account.")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                        }
                        Section("atproto Account") {
                            TextField("Handle or DID (e.g. you.bsky.social)", text: $handle)
                                .textInputAutocapitalization(.never)
                                .autocorrectionDisabled()
                                .keyboardType(.URL)
                        }
                        Section {
                            Button("Sign In & Inspect PDS", role: .destructive) {
                                model.previewPurgePdsWithSignIn(handle: handle)
                            }
                            .disabled(handle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || model.busy)
                            if model.pdsPurgeLoading {
                                HStack(spacing: 10) {
                                    ProgressView()
                                    Text("Waiting for OAuth sign-in and PDS inspection...")
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                }
                            }
                        }
                    }
                    .navigationTitle("Reset PDS Data")
                    .navigationBarTitleDisplayMode(.inline)
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("Cancel") {
                                model.clearPdsPurgeState()
                                dismiss()
                            }
                        }
                    }
                    .interactiveDismissDisabled(model.busy)
                    .onAppear {
                        if handle.isEmpty {
                            handle = initialHandle
                        }
                    }
                }
            }
        }
        .onChange(of: model.pdsResetBanner) { _, next in
            if next != nil {
                dismiss()
            }
        }
    }
}
