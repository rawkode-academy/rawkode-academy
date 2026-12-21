import AVFoundation
import CoreImage
import CoreImage.CIFilterBuiltins
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

/// Renders a crisp scannable QR code on a light background regardless of Dark Mode.
public struct QRCodeView: View {
    public let payload: String
    public var size: CGFloat = 220

    public init(payload: String, size: CGFloat = 220) {
        self.payload = payload
        self.size = size
    }

    public var body: some View {
        Group {
            if let image = generateQRImage(from: payload) {
                #if canImport(UIKit)
                Image(uiImage: image)
                    .interpolation(.none)
                    .resizable()
                    .scaledToFit()
                #endif
            } else {
                ContentUnavailableView(
                    "QR Code Unavailable",
                    systemImage: "qrcode",
                    description: Text("Copy the text key instead.")
                )
            }
        }
        .frame(width: size, height: size)
        .padding(16)
        .background(Color.white)
        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        .shadow(color: .black.opacity(0.08), radius: 8, y: 2)
    }

    #if canImport(UIKit)
    private func generateQRImage(from string: String) -> UIImage? {
        let context = CIContext()
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(string.utf8)
        filter.correctionLevel = "M"
        guard let output = filter.outputImage else { return nil }
        let scaled = output.transformed(by: CGAffineTransform(scaleX: 10, y: 10))
        guard let cgImage = context.createCGImage(scaled, from: scaled.extent) else {
            return nil
        }
        return UIImage(cgImage: cgImage)
    }
    #endif
}

/// Camera-backed QR scanner sheet for `dernpair:` and `otpauth://` codes,
/// with manual paste fallback when camera access is unavailable.
public struct QRScannerSheet: View {
    public let title: String
    public let subtitle: String
    public let placeholder: String
    public let accept: (String) -> Result<String, QRScanValidationError>
    public let onScanned: (String) -> Void
    @Environment(\.dismiss) private var dismiss

    @State private var manualText = ""
    @State private var validationError: String?
    @State private var cameraAuthorized: Bool?

    public init(
        title: String,
        subtitle: String,
        placeholder: String = "Paste scanned value",
        accept: @escaping (String) -> Result<String, QRScanValidationError>,
        onScanned: @escaping (String) -> Void
    ) {
        self.title = title
        self.subtitle = subtitle
        self.placeholder = placeholder
        self.accept = accept
        self.onScanned = onScanned
    }

    public var body: some View {
        NavigationStack {
            VStack(spacing: 16) {
                Text(subtitle)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal)

                #if canImport(UIKit)
                if cameraAuthorized == true {
                    CameraPreviewRepresentable { code in
                        handleCandidate(code)
                    }
                    .frame(maxWidth: .infinity)
                    .frame(height: 280)
                    .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
                    .overlay(
                        RoundedRectangle(cornerRadius: 18, style: .continuous)
                            .strokeBorder(.white.opacity(0.35), lineWidth: 1.5)
                    )
                    .padding(.horizontal)
                } else {
                    ContentUnavailableView(
                        cameraAuthorized == false ? "Camera Access Needed" : "Preparing Camera",
                        systemImage: "qrcode.viewfinder",
                        description: Text("Allow Camera access in Settings or paste the code below.")
                    )
                    .frame(height: 220)
                }
                #endif

                if let validationError {
                    Text(validationError)
                        .font(.footnote)
                        .foregroundStyle(.red)
                        .padding(.horizontal)
                }

                VStack(alignment: .leading, spacing: 8) {
                    Text("Or paste manually")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                    HStack {
                        TextField(placeholder, text: $manualText)
                            .textFieldStyle(.roundedBorder)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        Button("Use") {
                            handleCandidate(manualText)
                        }
                        .buttonStyle(.borderedProminent)
                        .disabled(manualText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    }
                }
                .padding(.horizontal)

                Spacer()
            }
            .padding(.top)
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
            }
            .task {
                await checkCameraAuthorization()
            }
        }
    }

    private func handleCandidate(_ raw: String) {
        switch accept(raw.trimmingCharacters(in: .whitespacesAndNewlines)) {
        case .success(let normalized):
            onScanned(normalized)
            dismiss()
        case .failure(let err):
            validationError = err.message
        }
    }

    private func checkCameraAuthorization() async {
        #if targetEnvironment(simulator)
        cameraAuthorized = false
        #else
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .authorized:
            cameraAuthorized = true
        case .notDetermined:
            cameraAuthorized = await AVCaptureDevice.requestAccess(for: .video)
        default:
            cameraAuthorized = false
        }
        #endif
    }
}

public struct QRScanValidationError: Error, Sendable {
    public let message: String

    public init(_ message: String) {
        self.message = message
    }
}

#if canImport(UIKit)
private struct CameraPreviewRepresentable: UIViewControllerRepresentable {
    let onDetected: (String) -> Void

    func makeUIViewController(context: Context) -> QRScannerViewController {
        let vc = QRScannerViewController()
        vc.onDetected = onDetected
        return vc
    }

    func updateUIViewController(_ uiViewController: QRScannerViewController, context: Context) {
        uiViewController.onDetected = onDetected
    }
}

/// Owns the capture session. Every call to it runs on its own serial
/// queue, as AVFoundation asks, which is what makes it safe to share.
private final class CaptureSession: @unchecked Sendable {
    let session = AVCaptureSession()
    private let queue = DispatchQueue(label: "academy.rawkode.dern.qrscanner")

    func configure(delegate: QRScannerViewController) {
        queue.async {
            let session = self.session
            guard session.inputs.isEmpty,
                  let device = AVCaptureDevice.default(for: .video),
                  let input = try? AVCaptureDeviceInput(device: device),
                  session.canAddInput(input) else {
                return
            }
            session.beginConfiguration()
            session.addInput(input)
            let output = AVCaptureMetadataOutput()
            if session.canAddOutput(output) {
                session.addOutput(output)
                output.setMetadataObjectsDelegate(delegate, queue: .main)
                if output.availableMetadataObjectTypes.contains(.qr) {
                    output.metadataObjectTypes = [.qr]
                }
            }
            session.commitConfiguration()
            session.startRunning()
        }
    }

    func start() {
        queue.async {
            if !self.session.isRunning { self.session.startRunning() }
        }
    }

    func stop() {
        queue.async {
            if self.session.isRunning { self.session.stopRunning() }
        }
    }
}

private final class QRScannerViewController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
    var onDetected: ((String) -> Void)?
    private let capture = CaptureSession()
    private var previewLayer: AVCaptureVideoPreviewLayer?
    private var lastDelivered: String?

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black

        let layer = AVCaptureVideoPreviewLayer(session: capture.session)
        layer.videoGravity = .resizeAspectFill
        view.layer.addSublayer(layer)
        previewLayer = layer

        capture.configure(delegate: self)
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        previewLayer?.frame = view.bounds
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        capture.start()
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        capture.stop()
    }

    nonisolated func metadataOutput(
        _ output: AVCaptureMetadataOutput,
        didOutput metadataObjects: [AVMetadataObject],
        from connection: AVCaptureConnection
    ) {
        // Only the decoded text crosses into the main actor.
        let scanned = (metadataObjects.first as? AVMetadataMachineReadableCodeObject)?.stringValue
        MainActor.assumeIsolated {
            guard let value = scanned, value != lastDelivered else {
                return
            }
            lastDelivered = value
            onDetected?(value)
        }
    }
}
#endif
