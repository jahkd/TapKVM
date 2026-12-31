@preconcurrency import AVFoundation
import CoreImage
import PhotosUI
import SwiftUI

/// Scan the pairing code of a box with the camera, or choose a picture of it.
struct ScanSheet: View {
    let m: AppModel
    @State private var allowed = AVCaptureDevice.authorizationStatus(for: .video)
    @State private var picked: PhotosPickerItem?
    @State private var none = false
    @Environment(\.openURL) private var open

    var body: some View {
        Title("Scan pairing code")
        Small("On the box's admin page, open Clients & users and add a client. Then point the camera at the code.")
        switch allowed {
        case .authorized where AVCaptureDevice.default(for: .video) != nil:
            CameraView { m.code($0) }.aspectRatio(1, contentMode: .fit).frame(maxWidth: 420).clipShape(.rect(cornerRadius: 16)).frame(maxWidth: .infinity)
                .accessibilityLabel("The picture of the camera")
        case .authorized: Small("This device has no camera that TapKVM can use.")
        case .notDetermined: ProgressView().task {
                _ = await AVCaptureDevice.requestAccess(for: .video)
                allowed = AVCaptureDevice.authorizationStatus(for: .video)
            }
        default:
            Small("The camera is off for TapKVM. Allow it in the iOS settings, or choose a picture of the code.")
            Button("iOS settings") { if let u = URL(string: UIApplication.openSettingsURLString) { open(u) } }.buttonStyle(Outlined())
        }
        if none { Small("There is no pairing code in this picture.", error: true) }
        Flow {
            // The system shows the photos: TapKVM gets only the picture that you choose.
            PhotosPicker("Choose a picture", selection: $picked, matching: .images).buttonStyle(Outlined())
            Button("Type address") { m.open(.add) }.buttonStyle(Outlined())
        }
        .onChange(of: picked) { _, item in
            guard let item else { return }
            picked = nil
            Task {
                let text = (try? await item.loadTransferable(type: Data.self)).flatMap(codeInPicture)
                none = text == nil
                if let text { m.code(text) }
            }
        }
    }
}

/// The text of the QR code in a picture, or nil.
func codeInPicture(_ data: Data) -> String? {
    guard let image = CIImage(data: data) else { return nil }
    let found = CIDetector(ofType: CIDetectorTypeQRCode, context: nil, options: [CIDetectorAccuracy: CIDetectorAccuracyHigh])?.features(in: image) ?? []
    return found.lazy.compactMap { ($0 as? CIQRCodeFeature)?.messageString }.first
}

private struct CameraView: UIViewRepresentable {
    let found: (String) -> Void

    func makeUIView(context: Context) -> Preview { Preview(found) }
    func updateUIView(_ v: Preview, context: Context) {}
    static func dismantleUIView(_ v: Preview, coordinator: ()) { v.stop() }

    final class Preview: UIView, AVCaptureMetadataOutputObjectsDelegate {
        private let session = AVCaptureSession()
        private let work = DispatchQueue(label: "org.tapkvm.camera")
        private let found: (String) -> Void
        private var last = ""

        override class var layerClass: AnyClass { AVCaptureVideoPreviewLayer.self }

        init(_ found: @escaping (String) -> Void) {
            self.found = found
            super.init(frame: .zero)
            let output = AVCaptureMetadataOutput()
            guard let camera = AVCaptureDevice.default(for: .video), let input = try? AVCaptureDeviceInput(device: camera),
                  session.canAddInput(input), session.canAddOutput(output) else { return }
            session.addInput(input)
            session.addOutput(output)
            output.setMetadataObjectsDelegate(self, queue: .main)
            output.metadataObjectTypes = [.qr]
            let l = layer as? AVCaptureVideoPreviewLayer
            l?.session = session
            l?.videoGravity = .resizeAspectFill
            turn()
            let s = session
            work.async { s.startRunning() }
        }

        required init?(coder: NSCoder) { nil }

        func stop() {
            let s = session
            work.async { s.stopRunning() }
        }

        override func layoutSubviews() {
            super.layoutSubviews()
            turn()
        }

        /// The picture stands upright when the device is held wide.
        private func turn() {
            let angle: CGFloat = switch window?.windowScene?.effectiveGeometry.interfaceOrientation {
            case .landscapeRight: 0
            case .landscapeLeft: 180
            case .portraitUpsideDown: 270
            default: 90
            }
            if let c = (layer as? AVCaptureVideoPreviewLayer)?.connection, c.isVideoRotationAngleSupported(angle) { c.videoRotationAngle = angle }
        }

        nonisolated func metadataOutput(_ output: AVCaptureMetadataOutput, didOutput objects: [AVMetadataObject], from connection: AVCaptureConnection) {
            let text = objects.lazy.compactMap { ($0 as? AVMetadataMachineReadableCodeObject)?.stringValue }.first
            MainActor.assumeIsolated {
                // The same wrong code gives one message, not one for each picture.
                guard let text, text != last else { return }
                last = text
                found(text)
            }
        }
    }
}
