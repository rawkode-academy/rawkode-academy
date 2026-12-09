import DernKit
import SwiftUI

struct VaultsHomeView: View {
    @Bindable var model: DernAppModel
    var onSelectVaultInSplitView: ((VaultSummary) -> Void)?

    @State private var searchQuery = ""
    @State private var showingNewVault = false
    @State private var showingJoinVault = false

    var body: some View {
        List {
            if model.sessionExpired {
                Section {
                    VStack(alignment: .leading, spacing: 8) {
                        Label("Sign-in session expired", systemImage: "exclamationmark.triangle.fill")
                            .font(.headline)
                            .foregroundStyle(.red)
                        Text("Cached vaults still open offline, but syncing requires signing in again.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        Button("Sign In Again") {
                            model.reauthorizeSession()
                        }
                        .buttonStyle(.borderedProminent)
                        .disabled(model.busy)
                    }
                    .padding(.vertical, 4)
                }
            }

            if !model.pendingWrites.isEmpty {
                let hasConflicts = model.pendingWrites.contains { $0.conflict != nil }
                Section {
                    VStack(alignment: .leading, spacing: 8) {
                        Label(
                            hasConflicts
                                ? "\(model.pendingWrites.count) offline write(s) with conflicts"
                                : "\(model.pendingWrites.count) pending offline write(s)",
                            systemImage: "icloud.slash"
                        )
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(hasConflicts ? .red : .orange)
                        HStack {
                            Button("Sync Now") {
                                Task { await model.flushOutbox() }
                            }
                            .buttonStyle(.borderedProminent)
                            .disabled(model.busy)
                            NavigationLink("Review Outbox") {
                                OutboxAndConflictsView(model: model)
                            }
                            .buttonStyle(.bordered)
                        }
                    }
                    .padding(.vertical, 4)
                }
            }

            if let hits = model.searchHits, !searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                Section("Search Results (\(hits.count))") {
                    if hits.isEmpty {
                        Text("No matching items.")
                            .foregroundStyle(.secondary)
                    } else {
                        ForEach(hits, id: \.self) { hit in
                            NavigationLink {
                                SearchHitDestinationView(model: model, hit: hit)
                            } label: {
                                ItemSearchRow(hit: hit)
                            }
                        }
                    }
                }
            } else {
                Section("Quick Tools") {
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
                    NavigationLink {
                        ImportBackupView(model: model)
                    } label: {
                        Label("Import & Encrypted Backups", systemImage: "square.and.arrow.down.on.square")
                    }
                }

                Section("Vaults") {
                    if model.vaults.isEmpty {
                        Text(model.busy || model.syncing ? "Opening vaults..." : "No vaults yet. Tap + to create one.")
                            .foregroundStyle(.secondary)
                    } else {
                        ForEach(model.vaults, id: \.reference) { vault in
                            if let onSelectVaultInSplitView {
                                Button {
                                    onSelectVaultInSplitView(vault)
                                } label: {
                                    VaultRowContent(vault: vault)
                                }
                                .buttonStyle(.plain)
                            } else {
                                NavigationLink {
                                    VaultItemsView(model: model, vault: vault)
                                } label: {
                                    VaultRowContent(vault: vault)
                                }
                            }
                        }
                    }
                }
            }
        }
        .navigationTitle("Dern")
        .searchable(text: $searchQuery, prompt: "Search items, tags, URLs")
        .onChange(of: searchQuery) { _, next in
            Task { await model.searchAll(query: next) }
        }
        .refreshable {
            await model.loadUnlockedWorkspace(syncNetwork: true)
        }
        .toolbar {
            ToolbarItemGroup(placement: .topBarTrailing) {
                Button {
                    showingNewVault = true
                } label: {
                    Label("New Vault", systemImage: "plus")
                }
                Button {
                    showingJoinVault = true
                } label: {
                    Label("Join Vault", systemImage: "person.badge.plus")
                }
                Button {
                    model.lockNow()
                } label: {
                    Label("Lock", systemImage: "lock.fill")
                }
            }
        }
        .sheet(isPresented: $showingNewVault) {
            NewVaultSheet(model: model)
        }
        .sheet(isPresented: $showingJoinVault) {
            JoinVaultSheet(model: model)
        }
    }
}

private struct SearchHitDestinationView: View {
    @Bindable var model: DernAppModel
    let hit: SearchItemSummary

    var body: some View {
        Group {
            if let detail = model.selectedItem,
               detail.itemId == hit.itemId || detail.name == hit.name,
               let vault = model.vaults.first(where: { $0.reference == hit.vault }) {
                ItemDetailView(model: model, vault: vault, detail: detail)
            } else {
                ProgressView("Decrypting item...")
            }
        }
        .task(id: hit.itemId) {
            await model.openItem(vaultRef: hit.vault, name: hit.name)
        }
    }
}

private struct ItemSearchRow: View {
    let hit: SearchItemSummary

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(hit.name)
                    .font(.headline)
                if hit.favorite {
                    Image(systemName: "star.fill")
                        .font(.caption)
                        .foregroundStyle(.yellow)
                }
                if hit.hasTotp {
                    Text("TOTP")
                        .font(.caption2.weight(.semibold))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(.tint.opacity(0.15), in: Capsule())
                }
            }
            let meta = ([DernBridge.kindLabel(hit.kind)] + hit.tags).joined(separator: " · ")
            Text(meta)
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .padding(.vertical, 2)
    }
}

private struct VaultRowContent: View {
    let vault: VaultSummary

    var body: some View {
        HStack(spacing: 12) {
            let shared = !vault.role.isEmpty && vault.role != "owner"
            Image(systemName: shared ? "person.2.fill" : "folder.fill")
                .font(.title3)
                .foregroundStyle(.tint)
                .frame(width: 36, height: 36)
                .background(.tint.opacity(0.12), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            VStack(alignment: .leading, spacing: 2) {
                Text(vault.name)
                    .font(.headline)
                let countText = vault.itemCount == 1 ? "1 item" : "\(vault.itemCount) items"
                let subtitle = shared ? "\(countText) · \(vault.role)" : countText
                Text(subtitle)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            if !vault.warnings.isEmpty {
                Image(systemName: "exclamationmark.triangle.fill")
                    .foregroundStyle(.orange)
            }
        }
    }
}

struct NewVaultSheet: View {
    @Bindable var model: DernAppModel
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var personal = false

    var body: some View {
        NavigationStack {
            Form {
                TextField("Vault name", text: $name)
                Toggle(isOn: $personal) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Personal Vault")
                        Text("Personal vaults can never be shared with another account.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .navigationTitle("New Vault")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Create") {
                        let clean = name.trimmingCharacters(in: .whitespacesAndNewlines)
                        dismiss()
                        Task { await model.createVault(name: clean, personal: personal) }
                    }
                    .disabled(name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }
    }
}

struct JoinVaultSheet: View {
    @Bindable var model: DernAppModel
    @Environment(\.dismiss) private var dismiss
    @State private var reference = ""

    var body: some View {
        NavigationStack {
            Form {
                TextField("at:space/... reference", text: $reference)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                Text("Dern verifies the owner's out-of-band root fingerprint before wrapping or opening a shared vault.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            .navigationTitle("Join Vault")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Next") {
                        let ref = reference
                        dismiss()
                        Task { await model.startJoinVault(reference: ref) }
                    }
                    .disabled(reference.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }
    }
}
