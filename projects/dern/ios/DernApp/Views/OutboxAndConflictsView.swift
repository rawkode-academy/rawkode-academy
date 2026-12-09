import DernKit
import SwiftUI

struct OutboxAndConflictsView: View {
    @Bindable var model: DernAppModel

    var body: some View {
        List {
            Section {
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Offline Outbox (\(model.pendingWrites.count))")
                            .font(.headline)
                        Text("Changes queued offline sync with optimistic concurrency checks.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button("Sync All") {
                        Task { await model.flushOutbox() }
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(model.busy || model.pendingWrites.isEmpty)
                }
                if let summary = model.outboxFlush {
                    Text("Last sync: \(summary.syncedCount) synced, \(summary.conflictCount) conflicts, \(summary.deferredCount) deferred.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }

            Section("Queued Offline Writes") {
                if model.pendingWrites.isEmpty {
                    Text("No pending offline writes.")
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(model.pendingWrites, id: \.id) { pw in
                        VStack(alignment: .leading, spacing: 6) {
                            Text("\(pw.itemName) (\(pw.opKind))")
                                .font(.headline)
                            Text("\(pw.vaultName) · queued \(DernBridge.formatUnixSeconds(pw.createdAt))")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                            if let conflict = pw.conflict {
                                Text("Conflict: \(conflict)")
                                    .font(.caption)
                                    .foregroundStyle(.red)
                                HStack {
                                    Button("Keep Mine") {
                                        Task { await model.resolveOutboxConflict(writeId: pw.id, keepLocal: true) }
                                    }
                                    .buttonStyle(.borderedProminent)
                                    Button("Keep Remote") {
                                        Task { await model.resolveOutboxConflict(writeId: pw.id, keepLocal: false) }
                                    }
                                    .buttonStyle(.bordered)
                                }
                            } else {
                                Button("Discard Queued Edit", role: .destructive) {
                                    Task { await model.dropPendingWrite(writeId: pw.id) }
                                }
                                .buttonStyle(.bordered)
                            }
                        }
                        .padding(.vertical, 4)
                    }
                }
            }

            if !model.vaultConflicts.isEmpty {
                Section("Vault Multi-Writer Conflicts") {
                    ForEach(model.vaultConflicts, id: \.self) { conflict in
                        VStack(alignment: .leading, spacing: 8) {
                            Label(conflict.itemName, systemImage: "exclamationmark.triangle.fill")
                                .font(.headline)
                                .foregroundStyle(.red)
                            ForEach(conflict.branches, id: \.digestHex) { branch in
                                VStack(alignment: .leading, spacing: 4) {
                                    Text("v\(branch.version) by \(branch.authorDevice) · \(DernBridge.formatUnixSeconds(branch.updatedAt))" + (branch.isWinner ? " (winner)" : ""))
                                        .font(.caption.weight(.semibold))
                                    Text("\(branch.fields.count) fields")
                                        .font(.caption2)
                                        .foregroundStyle(.secondary)
                                    Button("Choose This Version") {
                                        Task {
                                            await model.resolveVaultConflict(
                                                vault: conflict.vault,
                                                itemId: conflict.itemId,
                                                branchDigestHex: branch.digestHex
                                            )
                                        }
                                    }
                                    .buttonStyle(.bordered)
                                }
                                .padding(8)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(.thinMaterial, in: RoundedRectangle(cornerRadius: 8))
                            }
                        }
                        .padding(.vertical, 4)
                    }
                }
            }
        }
        .navigationTitle("Outbox & Conflicts")
        .task {
            await model.refreshOutboxAndConflicts()
        }
    }
}
