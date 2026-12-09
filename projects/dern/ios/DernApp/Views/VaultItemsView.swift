import DernKit
import SwiftUI

struct VaultItemsView: View {
    @Bindable var model: DernAppModel
    let vault: VaultSummary

    @State private var query = ""
    @State private var showingNewItem = false
    @State private var showingMembers = false

    private var sourceItems: [ItemSummary] {
        switch model.itemFilter {
        case .active:
            return model.items
        case .favorites:
            return model.items.filter(\.favorite)
        case .archived:
            return model.archivedItems
        case .trash:
            return model.trashedItems
        }
    }

    private var filteredItems: [ItemSummary] {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return sourceItems }
        return sourceItems.filter { item in
            item.name.lowercased().contains(q) ||
            item.kind.lowercased().contains(q) ||
            item.tags.contains { $0.lowercased().contains(q) }
        }
    }

    var body: some View {
        List {
            Section {
                Picker("Filter", selection: $model.itemFilter) {
                    ForEach(ItemFilter.allCases) { filter in
                        Text(filter.rawValue).tag(filter)
                    }
                }
                .pickerStyle(.segmented)
                .listRowInsets(EdgeInsets(top: 6, leading: 16, bottom: 6, trailing: 16))
            }

            if !vault.warnings.isEmpty {
                Section("Vault Warnings") {
                    ForEach(vault.warnings, id: \.self) { warning in
                        Label(warning, systemImage: "exclamationmark.triangle.fill")
                            .font(.caption)
                            .foregroundStyle(.orange)
                    }
                }
            }

            Section {
                if filteredItems.isEmpty {
                    Text("No items in \(model.itemFilter.rawValue).")
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(filteredItems, id: \.itemId) { item in
                        NavigationLink {
                            ItemLoadDestinationView(model: model, vault: vault, item: item)
                        } label: {
                            VaultItemRow(item: item)
                        }
                    }
                }
            }
        }
        .navigationTitle(vault.name)
        .searchable(text: $query, prompt: "Filter \(vault.name)")
        .refreshable {
            await model.syncSelectedVault(vault)
        }
        .task(id: vault.reference) {
            await model.selectVault(vault)
        }
        .toolbar {
            ToolbarItemGroup(placement: .topBarTrailing) {
                Button {
                    showingMembers = true
                } label: {
                    Label("Members", systemImage: "person.2")
                }
                if vault.role != "reader" {
                    Button {
                        showingNewItem = true
                    } label: {
                        Label("New Item", systemImage: "plus")
                    }
                }
            }
        }
        .sheet(isPresented: $showingNewItem) {
            NavigationStack {
                ItemEditorView(model: model, vault: vault, existing: nil)
            }
        }
        .sheet(isPresented: $showingMembers) {
            NavigationStack {
                VaultMembersView(model: model, vault: vault)
            }
        }
    }
}

private struct ItemLoadDestinationView: View {
    @Bindable var model: DernAppModel
    let vault: VaultSummary
    let item: ItemSummary

    var body: some View {
        Group {
            if let detail = model.selectedItem,
               (detail.itemId == item.itemId || detail.name == item.name) {
                ItemDetailView(model: model, vault: vault, detail: detail)
            } else {
                ProgressView("Decrypting \(item.name)...")
            }
        }
        .task(id: item.itemId + item.name) {
            await model.openItem(vaultRef: vault.reference, name: item.name)
        }
    }
}

private struct VaultItemRow: View {
    let item: ItemSummary

    var body: some View {
        HStack(spacing: 12) {
            Text(String(item.name.trimmingCharacters(in: .whitespacesAndNewlines).prefix(1)).uppercased())
                .font(.headline)
                .foregroundStyle(.tint)
                .frame(width: 36, height: 36)
                .background(.tint.opacity(0.14), in: Circle())

            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(item.name)
                        .font(.headline)
                        .lineLimit(1)
                    if item.favorite {
                        Image(systemName: "star.fill")
                            .font(.caption)
                            .foregroundStyle(.yellow)
                    }
                    if item.needsRotation {
                        Image(systemName: "arrow.triangle.2.circlepath.circle.fill")
                            .font(.caption)
                            .foregroundStyle(.red)
                    }
                }
                HStack(spacing: 6) {
                    Text(DernBridge.kindLabel(item.kind))
                    if item.hasPasskey {
                        Text("· Passkey")
                    }
                    if item.hasTotp {
                        Text("· TOTP")
                    }
                    if !item.tags.isEmpty {
                        Text("· " + item.tags.joined(separator: ", "))
                    }
                }
                .font(.caption)
                .foregroundStyle(.secondary)
                .lineLimit(1)
            }
        }
        .padding(.vertical, 2)
    }
}
