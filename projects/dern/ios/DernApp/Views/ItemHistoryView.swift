import DernKit
import SwiftUI

struct ItemHistoryView: View {
    @Bindable var model: DernAppModel
    let vault: VaultSummary
    let itemName: String
    /// What the history is looked up by.
    let nameOrId: String

    @State private var fromVersion: UInt64?
    @State private var toVersion: UInt64?
    @State private var revealedDiffKeys: Set<String> = []
    @State private var restoreTarget: ItemHistoryVersion?

    var body: some View {
        List {
            if model.itemHistory.count >= 2 {
                Section("Compare Versions") {
                    Picker("From", selection: $fromVersion) {
                        ForEach(model.itemHistory, id: \.version) { ver in
                            Text("v\(ver.version)").tag(Optional(ver.version))
                        }
                    }
                    Picker("To", selection: $toVersion) {
                        ForEach(model.itemHistory, id: \.version) { ver in
                            Text("v\(ver.version)").tag(Optional(ver.version))
                        }
                    }
                    if model.itemDiff.isEmpty {
                        Text("No differences between selected versions.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    } else {
                        ForEach(Array(model.itemDiff.enumerated()), id: \.offset) { idx, diff in
                            let revealKey = "\(idx):\(diff.key)"
                            let revealed = !diff.secret || revealedDiffKeys.contains(revealKey)
                            HStack {
                                VStack(alignment: .leading, spacing: 4) {
                                    Text("\(diff.key) (\(diff.change))")
                                        .font(.subheadline.weight(.semibold))
                                    if let old = diff.oldValue {
                                        Text("- " + (revealed ? old : "••••••••"))
                                            .font(.system(.caption, design: .monospaced))
                                            .foregroundStyle(.red)
                                    }
                                    if let new = diff.newValue {
                                        Text("+ " + (revealed ? new : "••••••••"))
                                            .font(.system(.caption, design: .monospaced))
                                            .foregroundStyle(.green)
                                    }
                                }
                                Spacer()
                                if diff.secret {
                                    Button {
                                        if revealedDiffKeys.contains(revealKey) {
                                            revealedDiffKeys.remove(revealKey)
                                        } else {
                                            revealedDiffKeys.insert(revealKey)
                                        }
                                    } label: {
                                        Image(systemName: revealed ? "eye.slash" : "eye")
                                    }
                                    .buttonStyle(.borderless)
                                }
                            }
                        }
                    }
                }
            }

            Section("Timeline (\(model.itemHistory.count))") {
                ForEach(Array(model.itemHistory.enumerated()), id: \.element.version) { idx, ver in
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text("v\(ver.version)" + (idx == 0 ? " (current)" : ""))
                                .font(.headline)
                            Spacer()
                            Text(DernBridge.formatUnixSeconds(ver.updatedAt))
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        Text("\(ver.name) · \(DernBridge.kindLabel(ver.kind)) · by \(ver.authorDevice)")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        if idx > 0 && vault.role != "reader" {
                            Button("Restore v\(ver.version)") {
                                restoreTarget = ver
                            }
                            .buttonStyle(.bordered)
                        }
                    }
                    .padding(.vertical, 4)
                }
            }
        }
        .navigationTitle("Version History")
        .task(id: nameOrId) {
            await model.loadItemHistory(vaultRef: vault.reference, name: nameOrId)
            fromVersion = model.itemHistory.dropFirst().first?.version
            toVersion = model.itemHistory.first?.version
        }
        .onChange(of: fromVersion) { _, _ in refreshDiff() }
        .onChange(of: toVersion) { _, _ in refreshDiff() }
        .alert("Restore Version?", isPresented: Binding(
            get: { restoreTarget != nil },
            set: { if !$0 { restoreTarget = nil } }
        )) {
            Button("Cancel", role: .cancel) { restoreTarget = nil }
            Button("Restore") {
                if let target = restoreTarget {
                    restoreTarget = nil
                    Task { await model.restoreItemVersion(vault: vault, name: nameOrId, version: target.version) }
                }
            }
        } message: {
            Text("Creates a new version of \"\(itemName)\" using the contents from v\(restoreTarget?.version ?? 0).")
        }
    }

    private func refreshDiff() {
        guard let from = fromVersion, let to = toVersion, from != to else { return }
        Task { await model.loadVersionDiff(vaultRef: vault.reference, name: nameOrId, from: from, to: to) }
    }
}
