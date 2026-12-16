import AuthenticationServices
import DernKit
import SwiftUI

struct ExtensionRootView: View {
    let coordinator: CredentialProviderCoordinator
    let flow: ExtensionFlowMode
    let onSelectPassword: (_ user: String, _ password: String) -> Void
    let onCompletePasskeyAssertion: (_ assertion: PasskeyAssertionResult, _ clientDataHash: Data) -> Void
    let onCompletePasskeyRegistration: (_ created: PasskeyCreatedResult, _ clientDataHash: Data) -> Void
    let onCompleteOneTimeCode: (_ code: String) -> Void
    let onCompleteConfiguration: () -> Void
    let onCancel: () -> Void

    @Bindable var session: ExtensionSessionState

    init(
        coordinator: CredentialProviderCoordinator,
        flow: ExtensionFlowMode,
        onSelectPassword: @escaping (_ user: String, _ password: String) -> Void,
        onCompletePasskeyAssertion: @escaping (_ assertion: PasskeyAssertionResult, _ clientDataHash: Data) -> Void,
        onCompletePasskeyRegistration: @escaping (_ created: PasskeyCreatedResult, _ clientDataHash: Data) -> Void,
        onCompleteOneTimeCode: @escaping (_ code: String) -> Void,
        onCompleteConfiguration: @escaping () -> Void,
        onCancel: @escaping () -> Void
    ) {
        self.coordinator = coordinator
        self.flow = flow
        self.onSelectPassword = onSelectPassword
        self.onCompletePasskeyAssertion = onCompletePasskeyAssertion
        self.onCompletePasskeyRegistration = onCompletePasskeyRegistration
        self.onCompleteOneTimeCode = onCompleteOneTimeCode
        self.onCompleteConfiguration = onCompleteConfiguration
        self.onCancel = onCancel
        self._session = Bindable(wrappedValue: coordinator.sessionState)
    }

    var body: some View {
        ZStack {
            NavigationStack {
                Group {
                    if case .configuration = flow {
                        ExtensionConfigurationView(onDone: onCompleteConfiguration)
                    } else if session.notSetUp {
                        ContentUnavailableView(
                            "Dern Is Not Set Up",
                            systemImage: "key.slash",
                            description: Text("Open the Dern app first to create or pair an account.")
                        )
                    } else if !session.unlocked {
                        ExtensionUnlockView(
                            unlockMethod: session.unlockMethod,
                            passphrase: $session.passphrase,
                            busy: session.busy,
                            errorMessage: session.errorMessage,
                            onUnlockBiometrics: { Task { await unlockBiometricAndProceed() } },
                            onUnlockPassphrase: { Task { await unlockPassphraseAndProceed() } }
                        )
                    } else {
                        unlockedFlowBody
                    }
                }
                .navigationTitle(navigationTitle)
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    if case .configuration = flow {
                        EmptyView()
                    } else {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("Cancel") {
                                coordinator.lockAndWipe(cover: true)
                                onCancel()
                            }
                        }
                    }
                }
            }
            .disabled(session.privacyCovered)
            .accessibilityHidden(session.privacyCovered)

            if session.privacyCovered {
                Rectangle()
                    .fill(Color(uiColor: .systemBackground))
                    .ignoresSafeArea()
                    .overlay {
                        VStack(spacing: 12) {
                            Image(systemName: "lock.shield.fill")
                                .font(.system(size: 40))
                                .foregroundStyle(.tint)
                            Text("Dern Protected")
                                .font(.headline)
                        }
                    }
            }
        }
        .task {
            await initializeState()
        }
        .task {
            await coordinator.runIdleMonitor()
        }
        .onDisappear {
            coordinator.lockAndWipe(cover: true)
        }
    }

    @ViewBuilder
    private var unlockedFlowBody: some View {
        switch flow {
        case .loading, .configuration:
            ProgressView()

        case .error(let msg):
            ContentUnavailableView("Error", systemImage: "exclamationmark.triangle", description: Text(msg))

        case .passwordList(let identifiers):
            passwordPickerList(identifiers: identifiers, passkeys: [])

        case .passkeyAndPasswordList(let identifiers, let rpId, let clientDataHash, let allowedCredentials, let uvPref):
            passwordPickerList(
                identifiers: identifiers,
                passkeys: session.matchingPasskeys,
                onTapPasskey: { pk in
                    Task {
                        await executePasskeyAssertion(
                            rpId: rpId,
                            credentialIDs: [pk.credentialIdB64],
                            itemNameOrId: pk.itemId,
                            vault: pk.vault,
                            clientDataHash: clientDataHash,
                            uvPref: uvPref
                        )
                    }
                },
                allowedCredentials: allowedCredentials
            )

        case .oneTimeCodeList:
            List {
                if session.matchingTotps.isEmpty {
                    Text("No matching one-time code items found.")
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(session.matchingTotps, id: \.self) { entry in
                        Button {
                            Task { await selectOneTimeCode(vault: entry.vault, itemName: entry.name) }
                        } label: {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(entry.name)
                                    .font(.headline)
                                Text([entry.username, entry.vaultName].compactMap { $0 }.joined(separator: " · "))
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                }
            }

        case .providePassword:
            VStack(spacing: 16) {
                ProgressView("Providing password...")
                if let errorMessage = session.errorMessage {
                    Text(errorMessage).font(.caption).foregroundStyle(.red)
                }
            }
            .padding()

        case .providePasskey(let rpId, let userName, _, _, _, _, _):
            VStack(spacing: 16) {
                Image(systemName: "person.badge.key.fill")
                    .font(.system(size: 40))
                    .foregroundStyle(.tint)
                Text("Signing in to \(rpId)")
                    .font(.headline)
                Text(userName)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                if session.busy { ProgressView() }
                if let errorMessage = session.errorMessage {
                    Text(errorMessage).font(.caption).foregroundStyle(.red)
                }
            }
            .padding()

        case .provideOneTimeCode(_, let label, _):
            VStack(spacing: 16) {
                ProgressView("Generating code for \(label)...")
                if let errorMessage = session.errorMessage {
                    Text(errorMessage).font(.caption).foregroundStyle(.red)
                }
            }
            .padding()

        case .registerPasskey(let rpId, let userName, let userHandle, let clientDataHash, let algs, let excluded, let uvPref):
            Form {
                Section("Create Passkey") {
                    LabeledContent("Website / RP", value: rpId)
                    LabeledContent("Account", value: userName)
                    TextField("Item Name", text: $session.newPasskeyItemName)
                }
                if !session.writableVaults.isEmpty {
                    Section("Destination Vault") {
                        Picker("Vault", selection: $session.selectedVaultRef) {
                            ForEach(session.writableVaults, id: \.reference) { v in
                                Text(v.name).tag(v.reference)
                            }
                        }
                    }
                }
                if let errorMessage = session.errorMessage {
                    Section {
                        Text(errorMessage)
                            .font(.caption)
                            .foregroundStyle(.red)
                    }
                }
                Section {
                    Button {
                        Task {
                            await executePasskeyRegistration(
                                rpId: rpId,
                                userName: userName,
                                userHandle: userHandle,
                                clientDataHash: clientDataHash,
                                algorithms: algs,
                                excluded: excluded,
                                uvPref: uvPref
                            )
                        }
                    } label: {
                        Label("Save Passkey with Face ID", systemImage: "faceid")
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(session.busy || session.selectedVaultRef.isEmpty)
                }
            }
        }
    }

    @ViewBuilder
    private func passwordPickerList(
        identifiers: [ASCredentialServiceIdentifier],
        passkeys: [PasskeySummary],
        onTapPasskey: ((PasskeySummary) -> Void)? = nil,
        allowedCredentials: [Data] = []
    ) -> some View {
        let displayed = (session.showAllLogins ? session.allLogins : session.matchingLogins).filter { entry in
            let q = session.searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard !q.isEmpty else { return true }
            return entry.name.lowercased().contains(q) ||
                   (entry.username?.lowercased().contains(q) ?? false) ||
                   (entry.url?.lowercased().contains(q) ?? false)
        }
        List {
            if !passkeys.isEmpty, let onTapPasskey {
                Section("Passkeys") {
                    ForEach(passkeys, id: \.credentialIdB64) { pk in
                        Button {
                            onTapPasskey(pk)
                        } label: {
                            HStack {
                                Image(systemName: "person.badge.key.fill")
                                    .foregroundStyle(.tint)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(pk.userName)
                                        .font(.headline)
                                    Text("\(pk.rpId) · \(pk.vaultName)")
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                }
                            }
                        }
                    }
                }
            }

            Section(showAllLogins ? "All Logins" : "Matching Logins") {
                if displayed.isEmpty {
                    Text("No matching logins.")
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(displayed, id: \.self) { entry in
                        Button {
                            Task { await selectLogin(entry) }
                        } label: {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(entry.name)
                                    .font(.headline)
                                Text([entry.username, entry.vaultName].compactMap { $0 }.joined(separator: " · "))
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                }
            }

            Section {
                Button(session.showAllLogins ? "Show Matching Only" : "Search All Vault Logins") {
                    session.recordActivity()
                    session.showAllLogins.toggle()
                }
            }
        }
        .searchable(text: $session.searchQuery, prompt: "Search logins")
    }

    private var navigationTitle: String {
        switch flow {
        case .configuration: return "Dern AutoFill"
        case .registerPasskey: return "Save Passkey"
        case .oneTimeCodeList, .provideOneTimeCode: return "Verification Code"
        case .providePasskey: return "Sign In With Passkey"
        default: return "Dern AutoFill"
        }
    }

    // MARK: - Lifecycle & Execution

    private func initializeState() async {
        if case .configuration = flow { return }
        let lockGen = session.lockGeneration
        session.unlockMethod = try? coordinator.client.unlockMethod()
        let status = await coordinator.client.status()
        guard lockGen == session.lockGeneration else { return }
        switch status {
        case .notSetUp:
            session.notSetUp = true
        case .unlocked:
            session.recordActivity()
            session.unlocked = true
            await runPostUnlockFlow()
        case .locked:
            if session.unlockMethod == .deviceKey {
                await unlockBiometricAndProceed()
            }
        }
    }

    private func unlockBiometricAndProceed() async {
        let lockGen = session.lockGeneration
        session.busy = true
        session.errorMessage = nil
        do {
            try await coordinator.unlockWithSecureEnclave()
            guard lockGen == session.lockGeneration else {
                await coordinator.client.lock()
                return
            }
            session.recordActivity()
            session.unlocked = true
            await runPostUnlockFlow()
        } catch {
            if lockGen == session.lockGeneration {
                session.errorMessage = DernBridge.message(of: error)
            }
        }
        if lockGen == session.lockGeneration {
            session.busy = false
        }
    }

    private func unlockPassphraseAndProceed() async {
        guard !session.passphrase.isEmpty else { return }
        let lockGen = session.lockGeneration
        session.busy = true
        session.errorMessage = nil
        let entered = session.passphrase
        session.passphrase = ""
        do {
            try await coordinator.unlockWithPassphrase(entered)
            guard lockGen == session.lockGeneration else {
                await coordinator.client.lock()
                return
            }
            session.recordActivity()
            session.unlocked = true
            await runPostUnlockFlow()
        } catch {
            if lockGen == session.lockGeneration {
                session.errorMessage = DernBridge.message(of: error)
            }
        }
        if lockGen == session.lockGeneration {
            session.busy = false
        }
    }

    private func runPostUnlockFlow() async {
        let lockGen = session.lockGeneration
        guard session.unlocked else { return }
        do {
            switch flow {
            case .passwordList(let identifiers):
                let logins = try await coordinator.client.logins()
                guard lockGen == session.lockGeneration, session.unlocked else { return }
                session.allLogins = logins
                session.matchingLogins = CredentialIdentitySync.matchingLogins(for: identifiers, entries: logins)

            case .passkeyAndPasswordList(let identifiers, let rpId, _, let allowedCredentials, _):
                let logins = try await coordinator.client.logins()
                guard lockGen == session.lockGeneration, session.unlocked else { return }
                let pks = try await coordinator.client.listPasskeys(vault: nil, rpId: rpId)
                guard lockGen == session.lockGeneration, session.unlocked else { return }
                session.allLogins = logins
                session.matchingLogins = CredentialIdentitySync.matchingLogins(for: identifiers, entries: logins)
                let allowedB64 = Set(allowedCredentials.map { $0.base64URLEncodedString() })
                session.matchingPasskeys = allowedB64.isEmpty ? pks : pks.filter { allowedB64.contains($0.credentialIdB64) }

            case .oneTimeCodeList(let identifiers):
                let entries = try await coordinator.client.totpEntries()
                guard lockGen == session.lockGeneration, session.unlocked else { return }
                session.matchingTotps = CredentialIdentitySync.matchingTotpEntries(for: identifiers, entries: entries)

            case .providePassword(let req):
                try await completePasswordRequest(req)

            case .providePasskey(let rpId, _, let credId, let clientDataHash, let allowed, let recordId, let uvPref):
                let loc = CredentialRecordLocator.decode(recordId)
                await executePasskeyAssertion(
                    rpId: rpId,
                    credentialIDs: allowed.isEmpty ? [credId.base64URLEncodedString()] : allowed.map { $0.base64URLEncodedString() },
                    itemNameOrId: loc?.item,
                    vault: loc?.vault,
                    clientDataHash: clientDataHash,
                    uvPref: uvPref
                )

            case .provideOneTimeCode(let identifier, let label, let recordId):
                try await completeOneTimeCodeRequest(identifier: identifier, label: label, recordId: recordId)

            case .registerPasskey(let rpId, let userName, _, _, _, _, _):
                session.newPasskeyItemName = "\(rpId) (\(userName))"
                let vaults = try await coordinator.client.writableVaults()
                guard lockGen == session.lockGeneration, session.unlocked else { return }
                session.writableVaults = vaults
                if session.selectedVaultRef.isEmpty {
                    session.selectedVaultRef = vaults.first?.reference ?? ""
                }

            case .loading, .configuration, .error:
                break
            }
        } catch {
            if lockGen == session.lockGeneration, session.unlocked {
                session.errorMessage = DernBridge.message(of: error)
            }
        }
    }

    private func selectLogin(_ entry: LoginEntry) async {
        let lockGen = session.lockGeneration
        guard session.unlocked else { return }
        session.recordActivity()
        session.busy = true
        defer {
            if lockGen == session.lockGeneration {
                session.busy = false
            }
        }
        do {
            let detail = try await coordinator.client.item(vault: entry.vault, name: entry.name)
            guard lockGen == session.lockGeneration, session.unlocked else { return }
            let user = detail.fields.first { ["username", "email", "user"].contains($0.key) }?.value
                ?? entry.username
                ?? entry.name
            let password = detail.fields.first { $0.key == "password" }?.value ?? ""
            guard !password.isEmpty else {
                session.errorMessage = "Item has no password."
                return
            }
            onSelectPassword(user, password)
        } catch {
            if lockGen == session.lockGeneration, session.unlocked {
                session.errorMessage = DernBridge.message(of: error)
            }
        }
    }

    private func completePasswordRequest(_ req: ASPasswordCredentialRequest) async throws {
        let lockGen = session.lockGeneration
        guard session.unlocked else { return }
        guard let identity = req.credentialIdentity as? ASPasswordCredentialIdentity else {
            throw DernError.Failed(reason: "Missing password credential identity.")
        }
        if let loc = CredentialRecordLocator.decode(identity.recordIdentifier) {
            let detail = try await coordinator.client.item(vault: loc.vault, name: loc.item)
            guard lockGen == session.lockGeneration, session.unlocked else { return }
            let user = detail.fields.first { ["username", "email", "user"].contains($0.key) }?.value ?? identity.user
            let password = detail.fields.first { $0.key == "password" }?.value ?? ""
            guard !password.isEmpty else {
                throw DernError.Failed(reason: "Stored password is empty.")
            }
            onSelectPassword(user, password)
            return
        }
        let logins = try await coordinator.client.logins()
        guard lockGen == session.lockGeneration, session.unlocked else { return }
        let matches = CredentialIdentitySync.matchingLogins(for: [identity.serviceIdentifier], entries: logins)
        if let first = matches.first(where: { $0.username == identity.user }) ?? matches.first {
            await selectLogin(first)
        } else {
            throw DernError.Failed(reason: "Matching login could not be found.")
        }
    }

    private func selectOneTimeCode(vault: String, itemName: String) async {
        let lockGen = session.lockGeneration
        guard session.unlocked else { return }
        session.recordActivity()
        session.busy = true
        defer {
            if lockGen == session.lockGeneration {
                session.busy = false
            }
        }
        do {
            let detail = try await coordinator.client.item(vault: vault, name: itemName)
            guard lockGen == session.lockGeneration, session.unlocked else { return }
            guard let secret = extractTotpSecret(from: detail) else {
                session.errorMessage = "Selected item has no TOTP secret."
                return
            }
            let code = try totpNow(totp: secret)
            onCompleteOneTimeCode(code.code)
        } catch {
            if lockGen == session.lockGeneration, session.unlocked {
                session.errorMessage = DernBridge.message(of: error)
            }
        }
    }

    private func completeOneTimeCodeRequest(
        identifier: ASCredentialServiceIdentifier?,
        label: String,
        recordId: String?
    ) async throws {
        let lockGen = session.lockGeneration
        guard session.unlocked else { return }
        if let loc = CredentialRecordLocator.decode(recordId) {
            let detail = try await coordinator.client.item(vault: loc.vault, name: loc.item)
            guard lockGen == session.lockGeneration, session.unlocked else { return }
            if let secret = extractTotpSecret(from: detail) {
                let code = try totpNow(totp: secret)
                onCompleteOneTimeCode(code.code)
                return
            }
        }
        if let identifier {
            let entries = try await coordinator.client.totpEntries()
            guard lockGen == session.lockGeneration, session.unlocked else { return }
            let matches = CredentialIdentitySync.matchingTotpEntries(for: [identifier], entries: entries)
            if let first = matches.first {
                await selectOneTimeCode(vault: first.vault, itemName: first.name)
                return
            }
        }
        throw DernError.Failed(reason: "No TOTP secret found for \(label).")
    }

    private func executePasskeyAssertion(
        rpId: String,
        credentialIDs: [String],
        itemNameOrId: String?,
        vault: String?,
        clientDataHash: Data,
        uvPref: ASAuthorizationPublicKeyCredentialUserVerificationPreference
    ) async {
        let lockGen = session.lockGeneration
        guard session.unlocked else { return }
        session.recordActivity()
        session.busy = true
        session.errorMessage = nil
        defer {
            if lockGen == session.lockGeneration {
                session.busy = false
            }
        }
        do {
            let verified = try await coordinator.verifyPasskeyCeremony(
                reason: "Sign in to \(rpId) with your passkey",
                challenge: clientDataHash
            )
            guard lockGen == session.lockGeneration, session.unlocked else { return }
            if uvPref == .required && !verified {
                session.errorMessage = "User verification is required for this passkey."
                return
            }
            let res = try await coordinator.client.assertPasskey(
                params: PasskeyAssertionParams(
                    vault: vault,
                    rpId: rpId,
                    origin: "ios:webcredentials:\(rpId)",
                    challengeB64: clientDataHash.base64URLEncodedString(),
                    allowCredentialsB64: credentialIDs,
                    clientDataHashB64: clientDataHash.base64URLEncodedString(),
                    itemNameOrId: itemNameOrId,
                    userVerified: verified
                )
            )
            guard lockGen == session.lockGeneration, session.unlocked else { return }
            onCompletePasskeyAssertion(res, clientDataHash)
        } catch {
            if lockGen == session.lockGeneration, session.unlocked {
                session.errorMessage = DernBridge.message(of: error)
            }
        }
    }

    private func executePasskeyRegistration(
        rpId: String,
        userName: String,
        userHandle: Data,
        clientDataHash: Data,
        algorithms: [Int64],
        excluded: [Data],
        uvPref: ASAuthorizationPublicKeyCredentialUserVerificationPreference
    ) async {
        let lockGen = session.lockGeneration
        guard session.unlocked else { return }
        session.recordActivity()
        session.busy = true
        session.errorMessage = nil
        defer {
            if lockGen == session.lockGeneration {
                session.busy = false
            }
        }
        do {
            let verified = try await coordinator.verifyPasskeyCeremony(
                reason: "Create passkey for \(rpId)",
                challenge: clientDataHash
            )
            guard lockGen == session.lockGeneration, session.unlocked else { return }
            if uvPref == .required && !verified {
                session.errorMessage = "User verification is required to create this passkey."
                return
            }
            let cleanName = session.newPasskeyItemName.trimmingCharacters(in: .whitespacesAndNewlines)
            let created = try await coordinator.client.createPasskey(
                params: PasskeyCreateParams(
                    vault: session.selectedVaultRef,
                    rpId: rpId,
                    rpName: rpId,
                    origin: "ios:webcredentials:\(rpId)",
                    userHandleB64: userHandle.base64URLEncodedString(),
                    userName: userName,
                    userDisplayName: userName,
                    challengeB64: clientDataHash.base64URLEncodedString(),
                    pubKeyCredParams: algorithms,
                    excludeCredentialsB64: excluded.map { $0.base64URLEncodedString() },
                    itemName: cleanName.isEmpty ? nil : cleanName,
                    attachToLogin: nil,
                    userVerified: verified
                )
            )
            guard lockGen == session.lockGeneration, session.unlocked else { return }
            onCompletePasskeyRegistration(created, clientDataHash)
        } catch {
            if lockGen == session.lockGeneration, session.unlocked {
                session.errorMessage = DernBridge.message(of: error)
            }
        }
    }

    private func extractTotpSecret(from detail: ItemDetail) -> String? {
        if let f = detail.fields.first(where: { $0.key == "totp" && !$0.value.isEmpty }) {
            return f.value
        }
        for section in detail.sections {
            if let f = section.fields.first(where: { $0.kind == "totp" && !$0.value.isEmpty }) {
                return f.value
            }
        }
        return nil
    }
}

private struct ExtensionUnlockView: View {
    let unlockMethod: UnlockMethod?
    @Binding var passphrase: String
    let busy: Bool
    let errorMessage: String?
    let onUnlockBiometrics: () -> Void
    let onUnlockPassphrase: () -> Void

    var body: some View {
        VStack(spacing: 18) {
            Spacer()
            Image(systemName: "lock.fill")
                .font(.system(size: 36))
                .foregroundStyle(.tint)
            Text("Unlock Dern")
                .font(.title3.bold())
            if let errorMessage {
                Text(errorMessage)
                    .font(.caption)
                    .foregroundStyle(.red)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal)
            }
            if unlockMethod == .deviceKey {
                Button(action: onUnlockBiometrics) {
                    Label("Unlock with Face ID / Passcode", systemImage: "faceid")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
                .disabled(busy)
                .padding(.horizontal, 24)
            } else {
                VStack(spacing: 12) {
                    SecureField("Passphrase", text: $passphrase)
                        .textFieldStyle(.roundedBorder)
                        .onSubmit(onUnlockPassphrase)
                    Button("Unlock", action: onUnlockPassphrase)
                        .buttonStyle(.borderedProminent)
                        .controlSize(.large)
                        .disabled(passphrase.isEmpty || busy)
                }
                .padding(.horizontal, 24)
            }
            if busy { ProgressView() }
            Spacer()
        }
    }
}

private struct ExtensionConfigurationView: View {
    let onDone: () -> Void

    var body: some View {
        VStack(spacing: 18) {
            Spacer()
            Image(systemName: "checkmark.shield.fill")
                .font(.system(size: 48))
                .foregroundStyle(.tint)
            Text("Dern AutoFill Ready")
                .font(.title2.bold())
            Text("Dern supplies end-to-end encrypted passwords, WebAuthn passkeys, and TOTP verification codes directly from your Secure Enclave-protected vault.")
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .padding(.horizontal)
            Button("Done", action: onDone)
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
            Spacer()
        }
        .padding(24)
    }
}
