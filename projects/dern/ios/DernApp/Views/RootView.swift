import DernKit
import SwiftUI

struct RootView: View {
    @Bindable var model: DernAppModel
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass

    var body: some View {
        Group {
            switch model.screen {
            case .loading:
                ProgressView("Opening Dern...")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            case .welcome:
                WelcomeAndOnboardingView(model: model)
            case .emergencyKit(let result):
                EmergencyKitOnboardingView(model: model, result: result)
            case .locked:
                LockScreenView(model: model)
            case .unlocked:
                if horizontalSizeClass == .regular {
                    RegularWorkspaceView(model: model)
                } else {
                    CompactWorkspaceView(model: model)
                }
            }
        }
        .alert("Error", isPresented: Binding(
            get: { model.errorMessage != nil },
            set: { if !$0 { model.errorMessage = nil } }
        )) {
            Button("OK", role: .cancel) { model.errorMessage = nil }
        } message: {
            Text(model.errorMessage ?? "")
        }
        .overlay(alignment: .bottom) {
            if let notice = model.noticeMessage {
                NoticeBanner(text: notice) {
                    model.noticeMessage = nil
                }
                .padding(.bottom, 16)
                .padding(.horizontal)
                .transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
        .sheet(item: $model.sharingPrompt) { prompt in
            SharingPromptSheet(model: model, prompt: prompt)
        }
    }
}

private enum RegularSidebarSelection: Hashable {
    case vault(String)
    case watchtower
    case generator
    case outbox
    case trashArchive
    case importBackup
    case account
}

private struct RegularWorkspaceView: View {
    @Bindable var model: DernAppModel
    @State private var sidebarSelection: RegularSidebarSelection?
    @State private var showingNewVault = false
    @State private var showingJoinVault = false

    var body: some View {
        NavigationSplitView {
            List(selection: $sidebarSelection) {
                Section("Vaults") {
                    ForEach(model.vaults, id: \.reference) { vault in
                        Label {
                            HStack {
                                Text(vault.name)
                                Spacer()
                                Text("\(vault.itemCount)")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        } icon: {
                            Image(systemName: vault.role == "owner" || vault.role.isEmpty ? "folder.fill" : "person.2.fill")
                        }
                        .tag(RegularSidebarSelection.vault(vault.reference))
                    }
                }

                Section("Security & Tools") {
                    Label("Watchtower", systemImage: "shield.lefthalf.filled")
                        .tag(RegularSidebarSelection.watchtower)
                    Label("Generator", systemImage: "die.face.5.fill")
                        .tag(RegularSidebarSelection.generator)
                    Label {
                        HStack {
                            Text("Outbox")
                            if !model.pendingWrites.isEmpty {
                                Spacer()
                                Text("\(model.pendingWrites.count)")
                                    .font(.caption.weight(.semibold))
                                    .foregroundStyle(.orange)
                            }
                        }
                    } icon: {
                        Image(systemName: "icloud.slash")
                    }
                    .tag(RegularSidebarSelection.outbox)
                    Label("Trash & Archive", systemImage: "trash")
                        .tag(RegularSidebarSelection.trashArchive)
                    Label("Import & Backup", systemImage: "square.and.arrow.down.on.square")
                        .tag(RegularSidebarSelection.importBackup)
                    Label("Account & Devices", systemImage: "person.crop.circle")
                        .tag(RegularSidebarSelection.account)
                }
            }
            .navigationTitle("Dern")
            .toolbar {
                ToolbarItemGroup(placement: .topBarTrailing) {
                    Button {
                        showingNewVault = true
                    } label: {
                        Label("New Vault", systemImage: "folder.badge.plus")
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
            .refreshable {
                await model.loadUnlockedWorkspace(syncNetwork: true)
            }
        } content: {
            switch sidebarSelection {
            case .vault(let ref):
                if let vault = model.vaults.first(where: { $0.reference == ref }) {
                    VaultItemsView(model: model, vault: vault)
                } else {
                    ContentUnavailableView("Select a Vault", systemImage: "folder")
                }
            case .watchtower:
                WatchtowerView(model: model)
            case .generator:
                GeneratorStandaloneView(model: model)
            case .outbox:
                OutboxAndConflictsView(model: model)
            case .trashArchive:
                TrashArchiveView(model: model)
            case .importBackup:
                ImportBackupView(model: model)
            case .account:
                AccountAndDevicesView(model: model)
            case nil:
                VaultsHomeView(model: model) { selected in
                    sidebarSelection = .vault(selected.reference)
                }
            }
        } detail: {
            if let detail = model.selectedItem,
               let vault = model.vaults.first(where: { $0.reference == model.selectedVault?.reference }) ?? model.selectedVault {
                ItemDetailView(model: model, vault: vault, detail: detail)
            } else {
                ContentUnavailableView(
                    "No Item Selected",
                    systemImage: "key.fill",
                    description: Text("Choose a vault item to inspect its fields, TOTP codes, history, or attachments.")
                )
            }
        }
        .onChange(of: sidebarSelection) { _, next in
            if case .vault(let ref) = next,
               let vault = model.vaults.first(where: { $0.reference == ref }) {
                Task { await model.selectVault(vault) }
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

private struct CompactWorkspaceView: View {
    @Bindable var model: DernAppModel
    @State private var selectedTab = 0

    var body: some View {
        TabView(selection: $selectedTab) {
            NavigationStack {
                VaultsHomeView(model: model)
            }
            .tabItem {
                Label("Vaults", systemImage: "folder.fill")
            }
            .tag(0)

            NavigationStack {
                WatchtowerView(model: model)
            }
            .tabItem {
                Label("Watchtower", systemImage: "shield.lefthalf.filled")
            }
            .tag(1)

            NavigationStack {
                GeneratorStandaloneView(model: model)
            }
            .tabItem {
                Label("Generator", systemImage: "die.face.5.fill")
            }
            .tag(2)

            NavigationStack {
                ImportBackupView(model: model)
            }
            .tabItem {
                Label("Import", systemImage: "square.and.arrow.down.on.square")
            }
            .tag(3)

            NavigationStack {
                AccountAndDevicesView(model: model)
            }
            .tabItem {
                Label("Account", systemImage: "person.crop.circle")
            }
            .tag(4)
        }
    }
}

struct NoticeBanner: View {
    let text: String
    let onDismiss: () -> Void

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: "checkmark.circle.fill")
                .foregroundStyle(.green)
            Text(text)
                .font(.subheadline.weight(.medium))
                .lineLimit(2)
            Spacer()
            Button {
                onDismiss()
            } label: {
                Image(systemName: "xmark")
                    .font(.caption.weight(.bold))
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .shadow(color: .black.opacity(0.12), radius: 10, y: 4)
        .task(id: text) {
            try? await Task.sleep(for: .seconds(3.5))
            onDismiss()
        }
    }
}
