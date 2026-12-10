import DernKit
import SwiftUI

struct LockScreenView: View {
    @Bindable var model: DernAppModel
    @State private var passphrase = ""
    @State private var triggeredInitialPrompt = false

    private var usesDeviceKey: Bool {
        model.unlockMethod == .deviceKey
    }

    var body: some View {
        VStack(spacing: 20) {
            if let banner = model.pdsResetBanner {
                PdsResetBannerView(message: banner) {
                    model.pdsResetBanner = nil
                }
                .padding(.horizontal)
                .padding(.top, 12)
            }

            Spacer()

            Image(systemName: "lock.fill")
                .font(.system(size: 38))
                .foregroundStyle(.tint)
                .frame(width: 80, height: 80)
                .background(.tint.opacity(0.14), in: Circle())

            Text("Dern is Locked")
                .font(.title2.bold())

            if let did = model.account?.did ?? model.sessionPolicy.lastActiveAccountDid {
                Text(did)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .padding(.horizontal)
            }

            if usesDeviceKey {
                Button {
                    Task { await model.unlockWithSecureEnclave() }
                } label: {
                    Label("Unlock with Face ID / Passcode", systemImage: "faceid")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
                .disabled(model.busy)
                .padding(.horizontal, 28)
            } else {
                VStack(spacing: 12) {
                    SecureField("Passphrase", text: $passphrase)
                        .textFieldStyle(.roundedBorder)
                        .submitLabel(.go)
                        .onSubmit {
                            submitPassphrase()
                        }
                    Button {
                        submitPassphrase()
                    } label: {
                        Text("Unlock")
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.large)
                    .disabled(passphrase.isEmpty || model.busy)
                }
                .padding(.horizontal, 28)
            }

            if model.busy {
                ProgressView()
            }

            Spacer()
        }
        .task {
            if usesDeviceKey && !triggeredInitialPrompt {
                triggeredInitialPrompt = true
                await model.unlockWithSecureEnclave()
            }
        }
    }

    private func submitPassphrase() {
        guard !passphrase.isEmpty && !model.busy else { return }
        let entered = passphrase
        passphrase = ""
        Task { await model.unlockWithPassphrase(entered) }
    }
}
