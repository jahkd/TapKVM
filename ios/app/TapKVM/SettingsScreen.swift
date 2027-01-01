import AVFoundation
import Photos
import SwiftUI

/// Settings and its pages, as SettingsScreen.kt and Permissions.kt of the Android app.
struct SettingsScreen: View {
    let m: AppModel

    var body: some View {
        SettingsPage(m: m, title: "Settings", back: "Boxes") {
            Section {
                Picker("Default box", selection: Binding(get: { m.defaultBox?.address }, set: { a in m.chooseDefault(m.boxes.first { $0.address == a }) })) {
                    Text("None").tag(String?.none)
                    ForEach(m.boxes) { Text($0.name).tag(String?.some($0.address)) }
                }
            } header: { Text("Start") } footer: {
                Text("This box opens in full screen when TapKVM starts. The app only shows it: tap Take control to use its keyboard and mouse.")
            }
            Section {
                Picker("Theme", selection: Binding(get: { m.theme }, set: m.chooseTheme)) { ForEach(Theme.allCases, id: \.self) { Text($0.rawValue) } }
                    .pickerStyle(.segmented)
            } header: { Text("Appearance") } footer: { Text("Auto follows the dark mode of this device.") }
            Section {
                Picker("Video decoding", selection: Binding(get: { m.decoding }, set: m.chooseDecoding)) { ForEach(Decoding.allCases, id: \.self) { Text($0.rawValue) } }
                    .pickerStyle(.segmented)
            } header: { Text("Video decoding") } footer: { Text(decodingHint) }
            Section("This app") {
                row("Permissions", "What iOS allows TapKVM to do", .permissions(first: false))
                row("About", "Version \(appVersion), licence and project page", .about)
                row("Diagnostics", "What runs on this device, for a fault report", .diagnostics)
            }
        }
    }

    private func row(_ title: String, _ detail: String, _ page: Screen) -> some View {
        Button { m.show(page) } label: {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).foregroundStyle(.primary)
                    Text(detail).font(.footnote).foregroundStyle(Look.quiet)
                }
                Spacer()
                Image(systemName: "chevron.right").font(.footnote).foregroundStyle(Look.quiet)
            }
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
    }
}

/// What decodes now: the choice of the person can be another one, when the hardware failed.
func inUse(_ s: StreamInfo) -> String? { s.decoder.isEmpty ? nil : "In use now: \(s.decoder)" }

let decodingHint = "Automatic and Hardware use the video hardware. If it fails, the app continues in software. Select Software if the picture is wrong or late."
let appVersion = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "?"

/// A page with a title, on an iPad with a width that is easy to read.
struct SettingsPage<Content: View>: View {
    let m: AppModel
    let title: String
    /// The name of the page before it, or nil for no way back.
    let back: String?
    @ViewBuilder let content: Content

    var body: some View {
        NavigationStack {
            Form { content }
                .scrollContentBackground(.hidden).frame(maxWidth: 640).frame(maxWidth: .infinity).background(Look.background)
                .navigationTitle(title).navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    if let back {
                        ToolbarItem(placement: .topBarLeading) {
                            Button { Task { await m.back() } } label: { Label(back, systemImage: "chevron.left") }
                        }
                    }
                }
        }
    }
}

struct AboutScreen: View {
    let m: AppModel
    private let project = "https://github.com/jahkd/TapKVM"

    var body: some View {
        SettingsPage(m: m, title: "About", back: "Settings") {
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    Text("TapKVM for iPhone and iPad").font(.title3.weight(.semibold))
                    Text("Version \(appVersion)")
                    Text("Watch the HDMI picture of a TapKVM box and, when the box allows it, control the source from this device.")
                }
            }
            Section {
                line("Runs on", "\(UIDevice.current.systemName) \(UIDevice.current.systemVersion)")
                line("Licence", "MIT. Open-source parts are listed in THIRD_PARTY_NOTICES.md.")
                line("Video", "H.264, decoded by the video hardware or in software (OpenH264 by Cisco)")
                line("Security", "TLS to the box with its certificate pinned on first use")
            }
            Section {
                Link("Project page", destination: URL(string: project)!)
                Link("Open-source notices", destination: URL(string: project + "/blob/HEAD/THIRD_PARTY_NOTICES.md")!)
            }
        }
    }

    private func line(_ name: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(name)
            Text(value).font(.footnote).foregroundStyle(Look.quiet)
        }
        .accessibilityElement(children: .combine)
    }
}

/// What the box gets then: each part of `Decoding::about` in the engine (D259).
let sharedDetails = "An admin of the box can then see the version of this app, the system and the model. They also see what decodes the video, and what the video hardware can do. Each ten seconds, the app also sends numbers about the stream, such as its speed and lost pictures. It sends no picture. It has no names, addresses or files. The box forgets it when you disconnect."

struct DiagnosticsScreen: View {
    let m: AppModel

    var body: some View {
        let text = m.diagnostics()
        SettingsPage(m: m, title: "Diagnostics", back: "Settings") {
            Section {
                Text(text).font(.footnote.monospaced()).textSelection(.enabled)
                Button("Copy") {
                    UIPasteboard.general.string = text
                    m.say("Copied.")
                }
            } footer: { Text("What runs on this device, for a fault report. It has no addresses.") }
            Section {
                Toggle("Share device details with the box", isOn: Binding(get: { m.shareDetails }, set: m.chooseShareDetails))
            } footer: { Text(sharedDetails) }
        }
    }
}

/// What iOS allows the app (D228), and before the first use what each question is for.
struct PermissionsScreen: View {
    let m: AppModel
    let first: Bool
    @Environment(\.openURL) private var open
    @State private var camera = AVCaptureDevice.authorizationStatus(for: .video)
    @State private var photos = PHPhotoLibrary.authorizationStatus(for: .addOnly)

    var body: some View {
        SettingsPage(m: m, title: first ? "Before you start" : "Permissions", back: first ? nil : "Settings") {
            Section {
                // iOS does not tell an app the state of this one.
                row("Local network", "To find and reach the boxes on your network.", state: nil)
                if !first {
                    row("Camera", "To scan the pairing code of a box. You can also choose a picture of the code.", state: word(camera == .authorized, camera == .notDetermined))
                    row("Add to Photos", "To save the snapshots and recordings that you make.", state: word(photos == .authorized, photos == .notDetermined))
                }
            } header: {
                Text(first ? "iOS asks for this when TapKVM looks for your boxes." : "What iOS allows TapKVM to do.").textCase(nil)
            } footer: {
                Text("TapKVM adds its own snapshots and recordings to Photos and cannot see your other photos and videos.")
            }
            if first {
                Button("Continue") { Task { await m.back() } }.frame(maxWidth: .infinity)
            } else {
                Button("iOS settings") { if let u = URL(string: UIApplication.openSettingsURLString) { open(u) } }
            }
        }
    }

    private func word(_ on: Bool, _ asks: Bool) -> String { on ? "Allowed" : asks ? "Asked at the first use" : "Off" }

    private func row(_ name: String, _ why: String, state: String?) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Text(name)
                Spacer()
                if let state { Text(state).font(.footnote).foregroundStyle(state == "Off" ? Look.error : Look.quiet) }
            }
            Text(why).font(.footnote).foregroundStyle(Look.quiet)
        }
        .accessibilityElement(children: .combine)
    }
}
