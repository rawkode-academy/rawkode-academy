import DernKit
import SwiftUI

struct WatchtowerView: View {
    @Bindable var model: DernAppModel
    @State private var includeArchived = false
    @State private var showDismissed = false
    @State private var selectedSeverity = "all"

    var body: some View {
        List {
            Section {
                Toggle(
                    "Check HaveIBeenPwned (k-Anonymity)",
                    isOn: Binding(
                        get: { model.watchtowerBreachCheckEnabled },
                        set: { enabled in Task { await model.setWatchtowerBreachCheckEnabled(enabled) } }
                    )
                )
                Toggle("Include Archived Items", isOn: $includeArchived)
                Button {
                    Task { await model.runWatchtower(includeArchived: includeArchived) }
                } label: {
                    HStack {
                        Label("Run Security Audit", systemImage: "shield.lefthalf.filled")
                        Spacer()
                        if model.busy { ProgressView() }
                    }
                }
                .disabled(model.busy)
            }

            if let report = model.watchtowerReport {
                Section("Score & Summary") {
                    HStack(spacing: 16) {
                        ZStack {
                            Circle()
                                .stroke(.secondary.opacity(0.2), lineWidth: 8)
                            Circle()
                                .trim(from: 0, to: CGFloat(report.summary.overallScore) / 100.0)
                                .stroke(scoreColor(report.summary.overallScore), style: StrokeStyle(lineWidth: 8, lineCap: .round))
                                .rotationEffect(.degrees(-90))
                            Text("\(report.summary.overallScore)")
                                .font(.title2.bold().monospacedDigit())
                        }
                        .frame(width: 68, height: 68)

                        VStack(alignment: .leading, spacing: 4) {
                            Text("Audited \(report.summary.totalItemsAudited) items (\(report.summary.totalPasswordsAudited) passwords)")
                                .font(.subheadline.weight(.semibold))
                            Text(summaryMetricsText(report.summary))
                                .font(.caption)
                                .foregroundStyle(.secondary)
                            if report.summary.hibpUnavailable {
                                Text("HIBP breach check skipped or offline.")
                                    .font(.caption2)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                    .padding(.vertical, 4)
                }

                Section {
                    Picker("Severity", selection: $selectedSeverity) {
                        Text("All").tag("all")
                        Text("Critical").tag("critical")
                        Text("High").tag("high")
                        Text("Medium").tag("medium")
                    }
                    .pickerStyle(.segmented)
                    Toggle("Show Dismissed (\(report.dismissedFindings.count))", isOn: $showDismissed)
                }

                let list = (showDismissed ? report.dismissedFindings : report.findings).filter {
                    selectedSeverity == "all" || $0.severity.lowercased() == selectedSeverity
                }

                Section(showDismissed ? "Dismissed Findings (\(list.count))" : "Active Findings (\(list.count))") {
                    if list.isEmpty {
                        Text(showDismissed ? "No dismissed alerts." : "No active security alerts.")
                            .foregroundStyle(.secondary)
                    } else {
                        ForEach(list, id: \.dismissalId) { finding in
                            VStack(alignment: .leading, spacing: 6) {
                                HStack {
                                    Text(finding.severity.uppercased())
                                        .font(.caption2.bold())
                                        .padding(.horizontal, 6)
                                        .padding(.vertical, 2)
                                        .background(severityColor(finding.severity).opacity(0.18), in: Capsule())
                                        .foregroundStyle(severityColor(finding.severity))
                                    Text(finding.title)
                                        .font(.headline)
                                }
                                Text(finding.detail)
                                    .font(.subheadline)
                                Text(finding.recommendation)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                HStack {
                                    if let vRef = finding.vault, let iId = finding.itemId {
                                        NavigationLink("Open Item") {
                                            WatchtowerItemLoaderView(model: model, vaultRef: vRef, itemId: iId, itemName: finding.itemName ?? "item")
                                        }
                                        .buttonStyle(.bordered)
                                    }
                                    Spacer()
                                    Button(showDismissed ? "Restore" : "Dismiss") {
                                        Task {
                                            await model.toggleWatchtowerDismissal(
                                                dismissalId: finding.dismissalId,
                                                dismiss: !showDismissed,
                                                includeArchived: includeArchived
                                            )
                                        }
                                    }
                                    .buttonStyle(.bordered)
                                }
                                .padding(.top, 2)
                            }
                            .padding(.vertical, 4)
                        }
                    }
                }
            }
        }
        .navigationTitle("Watchtower")
        .task {
            await model.refreshWatchtowerPolicy()
            if model.watchtowerReport == nil {
                await model.runWatchtower(includeArchived: false)
            }
        }
    }

    private func scoreColor(_ score: UInt8) -> Color {
        if score >= 85 { return .green }
        if score >= 60 { return .orange }
        return .red
    }

    private func severityColor(_ severity: String) -> Color {
        switch severity.lowercased() {
        case "critical": return .red
        case "high": return .orange
        case "medium": return .yellow
        default: return .blue
        }
    }

    private func summaryMetricsText(_ s: WatchtowerSummaryInfo) -> String {
        [
            s.breachedPasswords > 0 ? "\(s.breachedPasswords) breached" : nil,
            s.weakPasswords > 0 ? "\(s.weakPasswords) weak" : nil,
            s.reusedPasswords > 0 ? "\(s.reusedPasswords) reused" : nil,
            s.insecureUrls > 0 ? "\(s.insecureUrls) HTTP" : nil,
            s.missingTwoFactor > 0 ? "\(s.missingTwoFactor) no 2FA" : nil,
            s.needsRotation > 0 ? "\(s.needsRotation) rotate" : nil,
        ]
        .compactMap { $0 }
        .joined(separator: " · ")
        .nilIfEmpty ?? "All checks healthy"
    }
}

private struct WatchtowerItemLoaderView: View {
    @Bindable var model: DernAppModel
    let vaultRef: String
    let itemId: String
    let itemName: String

    var body: some View {
        Group {
            if let detail = model.openedDetail(itemId: itemId, in: vaultRef),
               let vault = model.vaults.first(where: { $0.reference == vaultRef }) {
                ItemDetailView(model: model, vault: vault, detail: detail)
            } else {
                ProgressView("Loading \(itemName)...")
            }
        }
        .task(id: vaultRef + itemId) {
            await model.openItem(vaultRef: vaultRef, itemId: itemId)
        }
    }
}

private enum GeneratorMode: String, CaseIterable, Identifiable {
    case password = "Password"
    case passphrase = "Passphrase"
    case pin = "PIN"
    case apiToken = "Token"
    case sshKey = "SSH"

    var id: String { rawValue }
}

struct GeneratorStandaloneView: View {
    @Bindable var model: DernAppModel

    var body: some View {
        GeneratorCoreView(model: model, domainHint: nil, onUse: nil)
            .navigationTitle("Generator")
    }
}

struct GeneratorSheet: View {
    @Bindable var model: DernAppModel
    let domainHint: String?
    let onUse: (GeneratedSecretInfo) -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            GeneratorCoreView(model: model, domainHint: domainHint) { generated in
                onUse(generated)
                dismiss()
            }
            .navigationTitle("Generate Secret")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") { dismiss() }
                }
            }
        }
    }
}

private struct GeneratorCoreView: View {
    @Bindable var model: DernAppModel
    let domainHint: String?
    let onUse: ((GeneratedSecretInfo) -> Void)?

    @State private var mode: GeneratorMode = .password
    @State private var pwLength: Double = 20
    @State private var pwUpper = true
    @State private var pwLower = true
    @State private var pwDigits = true
    @State private var pwSymbols = true
    @State private var pwNoAmbiguous = true

    @State private var words: Double = 5
    @State private var separator = "-"
    @State private var caseStyle = "lower"
    @State private var includeNumber = true
    @State private var includeSymbol = false

    @State private var pinLength: Double = 6
    @State private var avoidTrivialPin = true

    @State private var tokenFormat = "base64Url"
    @State private var tokenBytes: Double = 32
    @State private var tokenPrefix = ""

    @State private var sshComment = ""

    @State private var generated: GeneratedSecretInfo?
    @State private var showHistory = false

    var body: some View {
        Form {
            Section {
                Picker("Kind", selection: $mode) {
                    ForEach(GeneratorMode.allCases) { m in
                        Text(m.rawValue).tag(m)
                    }
                }
                .pickerStyle(.segmented)
            }

            if let generated {
                Section("Generated Output") {
                    // Not selectable: the secret is copied only through
                    // ClipboardManager (localOnly, expiring, wiped on lock).
                    Text(generated.value)
                        .font(.system(.body, design: .monospaced))

                    if let pub = generated.publicValue {
                        HStack(alignment: .top, spacing: 8) {
                            VStack(alignment: .leading, spacing: 4) {
                                Text("Public Key")
                                    .font(.caption.weight(.semibold))
                                    .foregroundStyle(.secondary)
                                Text(pub)
                                    .font(.system(.caption, design: .monospaced))
                            }
                            Spacer()
                            Button {
                                AppClipboard.manager.copy(pub, sensitive: false)
                                model.noticeMessage = "Copied public key"
                            } label: {
                                Image(systemName: "doc.on.doc")
                            }
                            .buttonStyle(.borderless)
                            .accessibilityLabel("Copy public key")
                        }
                    }

                    VStack(alignment: .leading, spacing: 4) {
                        HStack {
                            Text("Strength: \(generated.strength.level.capitalized)")
                                .font(.caption.weight(.semibold))
                            Spacer()
                            Text("\(Int(generated.strength.effectiveBits.rounded())) bits")
                                .font(.caption.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                        ProgressView(value: min(1.0, generated.strength.effectiveBits / 128.0))
                    }

                    HStack {
                        Button {
                            AppClipboard.manager.copy(generated.value, sensitive: true)
                            model.noticeMessage = "Copied (clears in 60s)"
                        } label: {
                            Label("Copy", systemImage: "doc.on.doc")
                        }
                        .buttonStyle(.bordered)

                        Button {
                            Task { await regenerate(recordHistory: true) }
                        } label: {
                            Label("Regenerate", systemImage: "arrow.clockwise")
                        }
                        .buttonStyle(.bordered)

                        if let onUse {
                            Spacer()
                            Button("Use") {
                                onUse(generated)
                            }
                            .buttonStyle(.borderedProminent)
                        }
                    }
                }
            }

            Section("Options") {
                switch mode {
                case .password:
                    Stepper("Length: \(Int(pwLength))", value: $pwLength, in: 8...64, step: 1)
                    Toggle("Uppercase (A-Z)", isOn: $pwUpper)
                    Toggle("Lowercase (a-z)", isOn: $pwLower)
                    Toggle("Digits (0-9)", isOn: $pwDigits)
                    Toggle("Symbols (!@#...)", isOn: $pwSymbols)
                    Toggle("Exclude Ambiguous (0O1lI)", isOn: $pwNoAmbiguous)

                case .passphrase:
                    Stepper("Words: \(Int(words))", value: $words, in: 3...12, step: 1)
                    Picker("Separator", selection: $separator) {
                        Text("Hyphen (-)").tag("-")
                        Text("Space ( )").tag(" ")
                        Text("Dot (.)").tag(".")
                        Text("Underscore (_)").tag("_")
                    }
                    Picker("Case", selection: $caseStyle) {
                        Text("lower").tag("lower")
                        Text("Title").tag("title")
                        Text("UPPER").tag("upper")
                        Text("randomWord").tag("randomWord")
                    }
                    Toggle("Include Number", isOn: $includeNumber)
                    Toggle("Include Symbol", isOn: $includeSymbol)

                case .pin:
                    Stepper("Digits: \(Int(pinLength))", value: $pinLength, in: 4...12, step: 1)
                    Toggle("Avoid Trivial (0000, 1234)", isOn: $avoidTrivialPin)

                case .apiToken:
                    Picker("Format", selection: $tokenFormat) {
                        Text("Base64URL").tag("base64Url")
                        Text("Hex").tag("hex")
                        Text("UUID v4").tag("uuidV4")
                    }
                    if tokenFormat != "uuidV4" {
                        Stepper("Bytes: \(Int(tokenBytes))", value: $tokenBytes, in: 16...64, step: 8)
                    }
                    TextField("Prefix (optional, e.g. dern_)", text: $tokenPrefix)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()

                case .sshKey:
                    TextField("Key comment (e.g. alice@iphone)", text: $sshComment)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                }

                Button("Generate New") {
                    Task { await regenerate(recordHistory: true) }
                }
                .buttonStyle(.borderedProminent)
            }

            Section("Encrypted History (30 Days)") {
                DisclosureGroup("Recent Generated Secrets (\(model.generatorHistory.count))", isExpanded: $showHistory) {
                    if model.generatorHistory.isEmpty {
                        Text("No recorded generator history.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    } else {
                        ForEach(model.generatorHistory, id: \.id) { entry in
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(entry.kind.uppercased() + (entry.domain.map { " · \($0)" } ?? ""))
                                        .font(.caption2.weight(.semibold))
                                        .foregroundStyle(.secondary)
                                    Text(entry.value)
                                        .font(.system(.caption, design: .monospaced))
                                        .lineLimit(1)
                                }
                                Spacer()
                                Button {
                                    AppClipboard.manager.copy(entry.value, sensitive: true)
                                    model.noticeMessage = "Copied from history (clears in 60s)"
                                } label: {
                                    Image(systemName: "doc.on.doc")
                                }
                                .buttonStyle(.borderless)
                            }
                        }
                        Button("Clear Generator History", role: .destructive) {
                            Task { await model.clearGeneratorHistory() }
                        }
                    }
                }
            }
        }
        .task {
            await model.loadGeneratorHistory()
            if generated == nil {
                await regenerate(recordHistory: false)
            }
        }
        .onChange(of: mode) { _, _ in
            Task { await regenerate(recordHistory: false) }
        }
    }

    private func regenerate(recordHistory: Bool) async {
        let params: GeneratorParams
        switch mode {
        case .password:
            params = .password(
                length: UInt32(pwLength),
                uppercase: pwUpper,
                lowercase: pwLower,
                digits: pwDigits,
                symbols: pwSymbols,
                excludeAmbiguous: pwNoAmbiguous,
                customCharset: nil
            )
        case .passphrase:
            params = .passphrase(
                words: UInt32(words),
                separator: separator,
                caseStyle: caseStyle,
                includeNumber: includeNumber,
                includeSymbol: includeSymbol
            )
        case .pin:
            params = .pin(length: UInt32(pinLength), avoidTrivial: avoidTrivialPin)
        case .apiToken:
            let p = tokenPrefix.trimmingCharacters(in: .whitespacesAndNewlines)
            params = .apiToken(format: tokenFormat, byteLen: UInt32(tokenBytes), prefix: p.isEmpty ? nil : p)
        case .sshKey:
            let c = sshComment.trimmingCharacters(in: .whitespacesAndNewlines)
            params = .sshKey(comment: c.isEmpty ? "dern@iphone" : c)
        }
        generated = await model.generateSecret(params: params, domain: domainHint, recordInHistory: recordHistory)
    }
}

private extension String {
    var nilIfEmpty: String? {
        isEmpty ? nil : self
    }
}
