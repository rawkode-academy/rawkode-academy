import DernKit
import SwiftUI

private let shareExpiryOptions: [(String, UInt64?)] = [
    ("Until removed", nil),
    ("1 hour", 3_600),
    ("1 day", 86_400),
    ("7 days", 604_800),
    ("30 days", 2_592_000),
]

struct VaultMembersView: View {
    @Bindable var model: DernAppModel
    let vault: VaultSummary
    @Environment(\.dismiss) private var dismiss

    @State private var showingShareSheet = false
    @State private var removingMember: MemberInfo?

    private var isOwner: Bool { vault.role == "owner" }

    var body: some View {
        List {
            Section {
                Text("Your role: \(vault.role.isEmpty ? "none" : vault.role)")
                    .font(.subheadline)
                if isOwner {
                    Button {
                        showingShareSheet = true
                    } label: {
                        Label("Share Vault", systemImage: "person.badge.plus")
                    }
                    Button {
                        Task { await model.rotateVaultKey(vault: vault) }
                    } label: {
                        Label("Rotate Vault Key", systemImage: "arrow.triangle.2.circlepath")
                    }
                    Button {
                        Task { await model.sweepExpiredMembers(vault: vault) }
                    } label: {
                        Label("Remove Expired Grants", systemImage: "clock.badge.xmark")
                    }
                }
            }

            Section("Members (\(model.members.count))") {
                ForEach(model.members, id: \.did) { member in
                    HStack {
                        VStack(alignment: .leading, spacing: 3) {
                            HStack(spacing: 6) {
                                Text(member.me ? "\(member.did) (you)" : member.did)
                                    .font(.subheadline.weight(.medium))
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                                if member.confirmed {
                                    Image(systemName: "checkmark.seal.fill")
                                        .font(.caption)
                                        .foregroundStyle(.green)
                                }
                            }
                            let expiryText = member.expiresAt.map { at in
                                (member.expired ? "expired " : "until ") + DernBridge.formatUnixSeconds(at)
                            }
                            let meta = [member.role, expiryText, member.confirmed ? nil : "unconfirmed"]
                                .compactMap { $0 }
                                .joined(separator: " · ")
                            Text(meta)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        Spacer()
                        if isOwner && !member.me {
                            Button(role: .destructive) {
                                removingMember = member
                            } label: {
                                Image(systemName: "person.fill.xmark")
                            }
                            .buttonStyle(.borderless)
                        }
                    }
                }
            }
        }
        .navigationTitle("\(vault.name) Members")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .confirmationAction) {
                Button("Done") { dismiss() }
            }
        }
        .task(id: vault.reference) {
            await model.loadMembers(vault: vault)
        }
        .sheet(isPresented: $showingShareSheet) {
            ShareTargetSheet(
                title: "Share \(vault.name)",
                roles: ["reader", "writer", "owner"],
                unlockMethod: model.unlockMethod
            ) { account, role, expiresIn, passphrase in
                Task {
                    await model.startShareVault(
                        vault: vault,
                        accountHandleOrDid: account,
                        role: role,
                        expiresIn: expiresIn,
                        reauthPassphrase: passphrase
                    )
                }
            }
        }
        .alert("Remove Member?", isPresented: Binding(
            get: { removingMember != nil },
            set: { if !$0 { removingMember = nil } }
        )) {
            Button("Cancel", role: .cancel) { removingMember = nil }
            Button("Remove & Rotate", role: .destructive) {
                if let m = removingMember {
                    removingMember = nil
                    Task { await model.removeMember(vault: vault, did: m.did) }
                }
            }
        } message: {
            Text("The vault key rotates immediately so \(removingMember?.did ?? "they") cannot read new items. Previously readable items are flagged for rotation.")
        }
    }
}

struct ShareTargetSheet: View {
    let title: String
    let roles: [String]
    let unlockMethod: UnlockMethod?
    let onShare: (_ account: String, _ role: String, _ expiresIn: UInt64?, _ reauthPassphrase: String?) -> Void
    @Environment(\.dismiss) private var dismiss

    @State private var account = ""
    @State private var selectedRole: String
    @State private var selectedExpiryIndex = 0
    @State private var reauthPassphrase = ""

    init(
        title: String,
        roles: [String],
        unlockMethod: UnlockMethod? = nil,
        onShare: @escaping (String, String, UInt64?, String?) -> Void
    ) {
        self.title = title
        self.roles = roles
        self.unlockMethod = unlockMethod
        self.onShare = onShare
        _selectedRole = State(initialValue: roles.first ?? "reader")
    }

    private var needsPassphraseReauth: Bool {
        selectedRole.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "owner"
            && unlockMethod == .passphrase
    }

    var body: some View {
        NavigationStack {
            Form {
                TextField("Handle or DID", text: $account)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .keyboardType(.URL)
                Picker("Role", selection: $selectedRole) {
                    ForEach(roles, id: \.self) { role in
                        Text(role.capitalized).tag(role)
                    }
                }
                .pickerStyle(.segmented)

                Picker("Duration", selection: $selectedExpiryIndex) {
                    ForEach(Array(shareExpiryOptions.enumerated()), id: \.offset) { idx, opt in
                        Text(opt.0).tag(idx)
                    }
                }
                if needsPassphraseReauth {
                    Section("Confirm Granting Owner Role") {
                        SecureField("Current Local Passphrase", text: $reauthPassphrase)
                    }
                }
            }
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Next") {
                        let acct = account.trimmingCharacters(in: .whitespacesAndNewlines)
                        let expires = shareExpiryOptions[selectedExpiryIndex].1
                        let pw = reauthPassphrase.isEmpty ? nil : reauthPassphrase
                        reauthPassphrase = ""
                        dismiss()
                        onShare(acct, selectedRole, expires, pw)
                    }
                    .disabled(
                        account.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                            || (needsPassphraseReauth && reauthPassphrase.isEmpty)
                    )
                }
            }
        }
    }
}

struct SharingPromptSheet: View {
    @Bindable var model: DernAppModel
    let prompt: SharingPromptState
    @State private var reauthPassphrase = ""

    var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 16) {
                switch prompt {
                case .compareAccount(let check, let joining, _, _, _, _, _):
                    Text(joining ? "Verify the vault owner's root fingerprint out of band before trusting this vault." : "Verify their root fingerprint out of band before wrapping vault keys.")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                    Text(check.did)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Text(DernBridge.groupFingerprint(check.fingerprint))
                        .font(.system(.body, design: .monospaced).weight(.semibold))
                        .padding()
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(.thinMaterial, in: RoundedRectangle(cornerRadius: 12))
                        .textSelection(.enabled)
                    if !joining && model.unlockMethod == .passphrase {
                        SecureField("Current Local Passphrase", text: $reauthPassphrase)
                            .textFieldStyle(.roundedBorder)
                    }
                    Spacer()
                    HStack {
                        Button("They Don't Match", role: .cancel) {
                            reauthPassphrase = ""
                            model.sharingPrompt = nil
                        }
                        .buttonStyle(.bordered)
                        Spacer()
                        Button("They Match") {
                            let pw = reauthPassphrase.isEmpty ? nil : reauthPassphrase
                            reauthPassphrase = ""
                            Task { await model.confirmSharingFingerprintMatch(prompt, reauthPassphrase: pw) }
                        }
                        .buttonStyle(.borderedProminent)
                        .disabled(!joining && model.unlockMethod == .passphrase && reauthPassphrase.isEmpty)
                    }

                case .showInvite(let invite, let did):
                    Text("Send \(did) the vault reference below. When joining, they verify your fingerprint.")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                    Text(invite.reference)
                        .font(.system(.footnote, design: .monospaced))
                        .padding()
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(.thinMaterial, in: RoundedRectangle(cornerRadius: 12))
                        .textSelection(.enabled)
                    Text("Your Fingerprint")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                    let fp = invite.anchor.split(separator: "#").last.map(String.init) ?? invite.anchor
                    Text(DernBridge.groupFingerprint(fp))
                        .font(.system(.callout, design: .monospaced))
                        .textSelection(.enabled)
                    Spacer()
                    HStack {
                        ShareLink(item: "I've shared a Dern vault with you. Join it with:\n\(invite.reference)") {
                            Label("Share Invite", systemImage: "square.and.arrow.up")
                        }
                        .buttonStyle(.bordered)
                        Spacer()
                        Button("Copy & Done") {
                            AppClipboard.manager.copy(invite.reference, sensitive: false)
                            model.sharingPrompt = nil
                        }
                        .buttonStyle(.borderedProminent)
                    }
                }
            }
            .padding(24)
            .navigationTitle(promptTitle)
            .navigationBarTitleDisplayMode(.inline)
        }
    }

    private var promptTitle: String {
        switch prompt {
        case .compareAccount(_, let joining, _, _, _, _, _):
            return joining ? "Check Owner Fingerprint" : "Check Recipient Fingerprint"
        case .showInvite:
            return "Vault Shared"
        }
    }
}
