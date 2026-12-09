import DernKit
import SwiftUI

struct TrashArchiveView: View {
    @Bindable var model: DernAppModel
    @State private var showTrash = true
    @State private var purgeTarget: VaultItemSummary?

    var body: some View {
        List {
            Section {
                Picker("View", selection: $showTrash) {
                    Text("Trash (\(model.allTrashedItems.count))").tag(true)
                    Text("Archive (\(model.allArchivedItems.count))").tag(false)
                }
                .pickerStyle(.segmented)
            }

            if showTrash {
                Section("Trashed Items") {
                    if model.allTrashedItems.isEmpty {
                        Text("Trash is empty.")
                            .foregroundStyle(.secondary)
                    } else {
                        ForEach(model.allTrashedItems, id: \.item.itemId) { entry in
                            let vault = model.vaults.first { $0.reference == entry.vault }
                            VStack(alignment: .leading, spacing: 6) {
                                Text(entry.item.name)
                                    .font(.headline)
                                Text("\(DernBridge.kindLabel(entry.item.kind)) · \(entry.vaultName)")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                if let vault, vault.role != "reader" {
                                    HStack {
                                        Button("Restore") {
                                            Task {
                                                await model.restoreTrashedItem(
                                                    vaultRef: entry.vault,
                                                    itemId: entry.item.itemId
                                                )
                                            }
                                        }
                                        .buttonStyle(.bordered)
                                        Button("Purge", role: .destructive) {
                                            purgeTarget = entry
                                        }
                                        .buttonStyle(.bordered)
                                    }
                                }
                            }
                            .padding(.vertical, 4)
                        }
                    }
                }
            } else {
                Section("Archived Items") {
                    if model.allArchivedItems.isEmpty {
                        Text("No archived items.")
                            .foregroundStyle(.secondary)
                    } else {
                        ForEach(model.allArchivedItems, id: \.item.itemId) { entry in
                            NavigationLink {
                                ArchivedItemLoaderView(model: model, entry: entry)
                            } label: {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(entry.item.name)
                                        .font(.headline)
                                    Text("\(DernBridge.kindLabel(entry.item.kind)) · \(entry.vaultName)")
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                }
                            }
                        }
                    }
                }
            }
        }
        .navigationTitle("Trash & Archive")
        .task {
            await model.loadTrashAndArchive()
        }
        .alert("Permanently Delete?", isPresented: Binding(
            get: { purgeTarget != nil },
            set: { if !$0 { purgeTarget = nil } }
        )) {
            Button("Cancel", role: .cancel) { purgeTarget = nil }
            Button("Delete Forever", role: .destructive) {
                if let target = purgeTarget {
                    purgeTarget = nil
                    Task {
                        await model.purgeTrashedItem(vaultRef: target.vault, itemId: target.item.itemId)
                    }
                }
            }
        } message: {
            Text("This purges \"\(purgeTarget?.item.name ?? "item")\" into an irreversible tombstone.")
        }
    }
}

private struct ArchivedItemLoaderView: View {
    @Bindable var model: DernAppModel
    let entry: VaultItemSummary

    var body: some View {
        Group {
            if let detail = model.selectedItem,
               detail.itemId == entry.item.itemId,
               let vault = model.vaults.first(where: { $0.reference == entry.vault }) {
                ItemDetailView(model: model, vault: vault, detail: detail)
            } else {
                ProgressView("Decrypting...")
            }
        }
        .task(id: entry.item.itemId) {
            await model.openItem(vaultRef: entry.vault, name: entry.item.name)
        }
    }
}
