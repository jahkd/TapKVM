import SwiftUI
import UIKit

/// The open sheet, drawn over the screen, as Sheets.kt of the Android app.
struct SheetBody: View {
    let m: AppModel
    let s: Sheet

    @Environment(\.dynamicTypeSize) private var text

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) { content }
                .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 20).padding(.top, 28).padding(.bottom, 20)
        }
        .background(Look.background)
        .presentationDetents(tall || text.isAccessibilitySize ? [.large] : [.medium, .large])
        .presentationDragIndicator(.visible)
    }

    private var tall: Bool {
        switch s {
        case .more, .keys, .details, .scan, .gestures: true
        default: false
        }
    }

    @ViewBuilder private var content: some View {
        switch s {
        case .trust(let t): TrustSheet(m: m, s: t)
        case .signIn(let i): SignInSheet(m: m, s: i)
        case .pair(let p): PairSheet(m: m, s: p)
        case .edit(let e): EditSheet(m: m, s: e)
        case .remove(_, let name): RemoveSheet(m: m, name: name)
        case .add: AddSheet(m: m)
        case .scan: ScanSheet(m: m)
        case .page(let p): PageSheet(m: m, s: p)
        case .confirm(let c): ConfirmSheet(m: m, s: c)
        case .ask(let q): AskSheet(m: m, q: q)
        case .more: MoreSheet(m: m)
        case .typeText: TypeTextSheet(m: m)
        case .sound: SoundSheet(m: m)
        case .shareDiagnostics: ShareDiagnosticsSheet(m: m)
        case .details: DetailsSheet(m: m)
        case .gestures: GesturesSheet(m: m)
        case .streamQuality: QualitySheet(m: m)
        case .mouseType: MouseTypeSheet(m: m)
        case .keys:
            Title("Send keys")
            ForEach(Array(m.specialKeys().enumerated()), id: \.offset) { i, label in MenuRow(nil, label) { m.sendSpecial(i) } }
        case .macros:
            Title("Macros")
            ForEach(m.stream.macros, id: \.self) { name in MenuRow(nil, name) { m.playMacro(name) } }
        case .power:
            Title("Power")
            MenuRow("wifi", "Wake over the network", "Starts a computer with Wake-on-LAN") { m.wake() }
            MenuRow("power", "Press the power button…", "The button must be wired to the box") { m.askPowerButton() }
        case .pictureSize:
            Title("Picture size")
            Choice(all: Fit.allCases, now: m.fit, label: \.rawValue, choose: m.chooseFit)
        case .videoDecoding:
            Title("Video decoding")
            Small(decodingHint)
            Choice(all: Decoding.allCases, now: m.decoding, label: \.rawValue, choose: m.chooseDecoding)
            if let now = inUse(m.stream) { Small(now) }
        }
    }
}

struct Title: View {
    let text: String
    init(_ text: String) { self.text = text }
    var body: some View { Text(text).font(.title2.weight(.semibold)).accessibilityAddTraits(.isHeader) }
}

private struct TrustSheet: View {
    let m: AppModel
    let s: Trust

    var body: some View {
        Title("Check the certificate")
        switch s.contact {
        case nil:
            HStack(spacing: 12) {
                ProgressView()
                Small("Contacting \(s.address)…")
            }
        case .failure(let e):
            Small("Could not reach \(s.address): \(e.text)", error: true)
            Button("Close") { m.closeSheet() }.buttonStyle(Outlined())
        case .success(let c):
            Text(c.name)
            Small("TapKVM boxes use their own certificate. Accept it only if it is the same as the one on the box's dashboard.")
            Fingerprint(of: c.fingerprint)
            if c.differs {
                Small("The box reports a different fingerprint. Something between this device and the box answered. Do not accept.", error: true)
            } else if !c.reported.isEmpty {
                Text("The box reports the same fingerprint.").foregroundStyle(Look.success)
            }
            Flow {
                Button("Accept") { Task { await m.accept() } }.buttonStyle(Filled()).disabled(c.differs)
                Button("Reject") { m.closeSheet() }.buttonStyle(Outlined())
            }
        }
    }
}

private struct SignInSheet: View {
    let m: AppModel
    let s: SignIn
    @State private var user = ""
    @State private var password = ""
    @State private var code = ""
    @State private var withPassword = false

    var body: some View {
        Title("Sign in to \(s.name)")
        if withPassword { passwordForm } else { PairingCode(m: m, s: s) { withPassword = true } }
    }

    @ViewBuilder private var passwordForm: some View {
        Small("This device does not keep the password. The box gives it a device token.")
        TextField("Username", text: $user).textContentType(.username).textInputAutocapitalization(.never).autocorrectionDisabled().modifier(Framed())
        SecretField(label: "Password", text: $password, type: .password)
        TextField("Authenticator code (if the account has one)", text: $code).textContentType(.oneTimeCode).keyboardType(.numberPad).modifier(Framed())
            .onChange(of: code) { _, now in
                let digits = String(now.filter(\.isNumber).prefix(8))
                if digits != now { code = digits }
            }
        if let e = s.error { Small(e, error: true) }
        Flow {
            Button(s.busy ? "Signing in…" : "Sign in") { Task { await m.signIn(user: user, password: password, code: code) } }
                .buttonStyle(Filled()).disabled(s.busy || user.trimmingCharacters(in: .whitespaces).isEmpty || password.isEmpty)
            Button("Later") { m.closeSheet() }.buttonStyle(Outlined())
            Button("Use a pairing code") { withPassword = false }.buttonStyle(Outlined()).disabled(s.busy)
        }
    }
}

/// The first way to sign in: 6 digits from the admin page. The sixth digit sends them.
private struct PairingCode: View {
    let m: AppModel
    let s: SignIn
    let password: () -> Void
    @State private var code = ""
    @FocusState private var typing: Bool

    var body: some View {
        Small("The box makes the code: on its admin page, open Clients & users and select Pairing code. It is valid for 10 minutes.")
        TextField("Pairing code (6 digits)", text: $code).keyboardType(.numberPad).font(.title2.monospaced()).modifier(Framed())
            .focused($typing).disabled(s.busy).onAppear { typing = true }
            .onChange(of: code) { before, now in
                let digits = String(now.filter { $0.isASCII && $0.isNumber }.prefix(6))
                if digits != now { code = digits } else if digits.count == 6, before != digits { Task { await m.pairCode(digits) } }
            }
        if let e = s.error { Small(e, error: true) }
        Flow {
            Button(s.busy ? "Signing in…" : "Sign in") { Task { await m.pairCode(code) } }.buttonStyle(Filled()).disabled(s.busy || code.count != 6)
            Button("Use a password", action: password).buttonStyle(Outlined()).disabled(s.busy)
        }
    }
}

private struct PairSheet: View {
    let m: AppModel
    let s: Pairing

    var body: some View {
        Title("Pair with this box")
        Text("Address: \(s.link.host)")
        Text("Code: \(s.link.code.prefix(3)) \(s.link.code.dropFirst(3))").monospaced()
        Fingerprint(of: s.link.fingerprint)
        if s.fromOtherApp {
            // A link from another app or a web page can come from anyone (D177).
            Small("Another app opened this pairing link. Pair only if the admin page of your box shows the same code now.", error: true)
        } else {
            Small("The code gives the certificate, so there is nothing to compare.")
        }
        Small("The box adds this device as “\(m.engine.ask("deviceName"))”. No password is necessary, and the device keeps none.")
        if let e = s.error { Small(e, error: true) }
        Flow {
            Button(s.busy ? "Pairing…" : "Pair") { Task { await m.pair() } }.buttonStyle(Filled()).disabled(s.busy)
            Button("Cancel") { m.closeSheet() }.buttonStyle(Outlined())
        }
    }
}

private struct EditSheet: View {
    let m: AppModel
    let s: Edit
    @State private var name: String
    @State private var tunnel = ""

    init(m: AppModel, s: Edit) {
        (self.m, self.s) = (m, s)
        _name = State(initialValue: s.name)
    }

    var body: some View {
        Title("Edit \(s.name)")
        TextField("Name", text: $name).modifier(Framed())
        Small("Internet address: only to use the box away from its network, through its Cloudflare tunnel. Use the host name from its admin page (Settings, Network, Remote access). The app tries the local network first, and uses the tunnel only when the box does not answer there.")
        SecretField(label: s.tunnel ? "Saved. Type a new one to replace it." : "Internet address (optional)", text: $tunnel)
        if let e = s.error { Small(e, error: true) }
        Flow {
            Button("Save") { Task { await m.saveEdit(name: String(name.prefix(64)), tunnel: tunnel) } }.buttonStyle(Filled())
            Button("Cancel") { m.closeSheet() }.buttonStyle(Outlined())
        }
        Button("Remove this box", role: .destructive) { m.open(.remove(address: s.address, name: s.name)) }.frame(minHeight: 44)
    }
}

private struct RemoveSheet: View {
    let m: AppModel
    let name: String

    var body: some View {
        Title("Remove \(name)?")
        Small("This removes its address, certificate and sign-in from this device. To connect again, add it and sign in again. The box keeps this device on its list until an admin removes it there.")
        Flow {
            Button("Remove") { Task { await m.remove() } }.buttonStyle(Filled())
            Button("Cancel") { m.closeSheet() }.buttonStyle(Outlined())
        }
    }
}

private struct AddSheet: View {
    let m: AppModel
    @State private var address = ""
    @FocusState private var typing: Bool

    var body: some View {
        Title("Add a box")
        Small("Type the box's address on this network. You check its certificate next.")
        TextField("tapkvm.lan or 192.0.2.10", text: $address).keyboardType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
            .submitLabel(.go).focused($typing).onSubmit(next).modifier(Framed()).accessibilityLabel("Address").onAppear { typing = true }
        Flow {
            Button("Next", action: next).buttonStyle(Filled()).disabled(address.trimmingCharacters(in: .whitespaces).isEmpty)
            Button { m.open(.scan) } label: { Label("Scan code instead", systemImage: "qrcode.viewfinder") }.buttonStyle(Outlined())
        }
    }

    private func next() { Task { await m.add(address) } }
}

/// What to say about the admin page of a box, or nil when the switch says it all.
func pageText(_ r: Result<PageStatus, Failure>?) -> String? {
    switch r {
    case nil: "Asking the box…"
    case .failure(let e): e.text
    case .success(let s):
        !s.canOpen ? "Your account on this box cannot open the admin page."
            : !s.tunnel ? "The box has no remote access: its admin page opens only on its own network." : nil
    }
}

/// The admin page of a box (D185): open it, and the switch.
private struct PageSheet: View {
    let m: AppModel
    let s: Page

    var body: some View {
        let r = m.pages[s.address]
        let page = try? r?.get()
        Title("Admin page of \(s.name)")
        if let page, page.tunnel, page.canOpen {
            Toggle(isOn: Binding(get: { page.remote }, set: { on in Task { await m.setPageRemote(s, on) } })) {
                Text("Admin page over the internet")
                Small(page.canChange ? "Open the full admin page away from home, through the box's tunnel." : "Only an administrator can change this.")
            }
            .disabled(!page.canChange || m.pageBusy != nil)
        }
        if let t = pageText(r) { Small(t) }
        if let e = s.error { Small(e, error: true) }
        if let busy = m.pageBusy, busy != s.address { Small("Another box is still being asked…") }
        Flow {
            if case .failure = r, let b = m.boxes.first(where: { $0.address == s.address }) {
                Button("Try again") { Task { await m.pageOptions(b) } }.buttonStyle(Filled())
            }
            if page?.canOpen == true {
                Button("Open admin page") { Task { await m.openPage(s) } }.buttonStyle(Filled()).disabled(m.pageBusy != nil)
            }
            Button("Close") { m.closeSheet() }.buttonStyle(Outlined())
            if r == nil || m.pageBusy == s.address { ProgressView().frame(height: 44) }
        }
    }
}

private struct ConfirmSheet: View {
    let m: AppModel
    let s: PageConfirm
    @State private var answer = ""

    private var title: String {
        switch s.ask {
        case .open: "Open the admin page of \(s.name)"
        case .turnOn: "Turn on the admin page over the internet"
        case .turnOff: "Turn off the admin page over the internet"
        }
    }

    var body: some View {
        Title(title)
        if s.ask == .turnOn {
            Small("Administrators can then open the full admin page from the internet with their signed-in TapKVM apps, also the terminal and the files. Use an authenticator on each administrator account.")
        }
        Small(s.code ? "Enter the 6-digit code from your authenticator app." : "Enter your TapKVM password for this box.")
        SecretField(label: s.code ? "Authenticator code" : "Password", text: $answer, type: s.code ? .oneTimeCode : .password)
        if let e = s.error { Small(e, error: true) }
        Flow {
            Button("Continue") {
                let a = answer
                answer = ""
                Task { await m.confirmPage(a) }
            }
            .buttonStyle(Filled()).disabled(s.busy || answer.trimmingCharacters(in: .whitespaces).isEmpty)
            Button("Cancel") { m.closeSheet() }.buttonStyle(Outlined())
            if s.busy { ProgressView().frame(height: 44) }
        }
    }
}

private struct AskSheet: View {
    let m: AppModel
    let q: Question

    var body: some View {
        Title(q.title)
        Small(q.text)
        Flow {
            Button(q.ok) { m.confirmed() }.buttonStyle(Filled())
            Button("Cancel") { m.closeSheet() }.buttonStyle(Outlined())
        }
    }
}

/// The sound of the open box in a few words.
@MainActor
func soundLine(_ m: AppModel) -> String {
    !m.stream.sound ? "This box sends no sound" : m.muted ? "Muted" : "Volume \(m.volume) %"
}

func speaker(_ muted: Bool) -> String { muted ? "speaker.slash" : "speaker.wave.2" }

/// The menu of the open box, as in the Android app (D257): actions as tiles, settings as rows with their value.
private struct MoreSheet: View {
    let m: AppModel
    @ScaledMetric private var wide = 210.0
    /// One column on the narrowest phone, also with the largest text.
    private var column: CGFloat { min(wide, 280) }

    var body: some View {
        let s = m.stream
        GroupName("Control")
        Tiles {
            Tile(s.control ? "lock.open" : "hand.tap", s.control ? "Release control" : takeLabel(s)) { m.toggleControl() }
            Tile("command", "Send keys") { m.open(.keys) }
            Tile("character.cursor.ibeam", "Type text") { m.open(.typeText) }
            Tile("doc.on.clipboard", "Type the clipboard") {
                if let t = UIPasteboard.general.string, !t.isEmpty { m.sendText(t) } else { m.say("The clipboard of this device has no text.") }
            }
            if !s.macros.isEmpty { Tile("play", "Macros") { m.open(.macros) } }
            if s.control, s.relative { Tile("dot.viewfinder", "Reset the pointer position") { m.rehome() } }
            Tile("hand.draw", "Gestures") { m.open(.gestures) }
            Tile("power", "Power") { m.open(.power) }
        }
        GroupName("Picture and connection")
        Tiles {
            Tile("camera", "Save snapshot") { Task { await m.snapshot() } }
            Tile(s.recording == nil ? "record.circle" : "stop.circle", s.recording == nil ? "Start recording" : "Stop recording", s.recording.map(clock)) {
                Task { await m.toggleRecording() }
            }
            Tile("arrow.clockwise", "Refresh the picture") { m.newPicture() }
            Tile("arrow.up.left.and.arrow.down.right", "Full screen", on: m.fullScreen) { m.toggleFullScreen() }
            Tile("chart.bar", "Statistics", on: m.statistics) { m.toggleStatistics() }
            Tile("info.circle", "Connection details") { m.open(.details) }
            Tile("arrow.triangle.2.circlepath", "Reconnect") { Task { await m.reconnect() } }
        }
        GroupName("Settings of this box")
        // Two columns in the wide sheet of an iPad.
        LazyVGrid(columns: [GridItem(.adaptive(minimum: column), spacing: 24)], alignment: .leading, spacing: 0) {
            ValueRow("aspectratio", "Picture size", m.fit.rawValue) { m.open(.pictureSize) }
            ValueRow("sparkles.tv", "Stream quality", qualityLine(s.quality)) { m.open(.streamQuality) }
            ValueRow("cpu", "Video decoding", m.decoding.rawValue) { m.open(.videoDecoding) }
            ValueRow(speaker(m.muted), "Sound", soundLine(m)) { m.open(.sound) }
            ValueRow("computermouse", "Mouse type", s.relative ? "Relative" : "Absolute") { m.open(.mouseType) }
            ValueRow("waveform.path.ecg", "Share diagnostics", m.shareDetails ? "On" : "Off") { m.open(.shareDiagnostics) }
        }
    }
}

func qualityLine(_ q: Quality?) -> String {
    guard let q else { return "Chosen by the box" }
    return q.auto || !q.levels.indices.contains(q.level) ? "Automatic" : q.levels[q.level]
}

private struct TypeTextSheet: View {
    let m: AppModel
    @State private var text = ""

    var body: some View {
        Title("Type text on the source")
        Small("The box types it key by key, in the source's keyboard layout.")
        SecretField(label: "Text or password", text: $text)
        Flow {
            Button("Send") { m.sendText(text) }.buttonStyle(Filled()).disabled(text.isEmpty)
            Button("Cancel") { m.closeSheet() }.buttonStyle(Outlined())
        }
    }
}

/// What the box gets then: each part of `Decoding::about` in the engine (D259), and how long it keeps it (D263).
let sharedDetails = "An admin of this box can then see the version of this app, the system and the model. They also see what decodes the video, and what the video hardware can do. The app also sends numbers about the stream, such as its speed and lost pictures. It sends no picture, no names, no addresses and no files. The box keeps the last 10 connections of this device, for 30 days at most. If you turn this off while you are connected, the box deletes them."

private struct ShareDiagnosticsSheet: View {
    let m: AppModel

    var body: some View {
        Title("Share diagnostics")
        Toggle("Share with this box", isOn: Binding(get: { m.shareDetails }, set: m.chooseShareDetails)).frame(minHeight: 48)
        Small(sharedDetails)
    }
}

private struct SoundSheet: View {
    let m: AppModel

    var body: some View {
        let works = m.stream.sound
        let shown = m.muted ? 0 : m.volume
        Title("Sound")
        Small(works ? "For this box only. The volume buttons change the volume of all apps." : "This box sends no sound.")
        HStack(spacing: 12) {
            Slider(value: Binding(get: { Double(shown) }, set: { m.changeVolume(Int($0.rounded()), done: false) }), in: 0...100) { Text("Volume") } onEditingChanged: { moves in
                if !moves { m.changeVolume(m.volume, done: true) }
            }
            Text("\(shown) %").font(.subheadline.monospacedDigit())
        }
        .disabled(!works)
        Toggle(isOn: Binding(get: { m.muted }, set: { _ in m.toggleMute() })) { Label("Mute", systemImage: speaker(true)) }.disabled(!works).frame(minHeight: 48)
    }
}

private struct QualitySheet: View {
    let m: AppModel

    var body: some View {
        let q = m.stream.quality
        Title("Stream quality")
        Small(q == nil ? "The box chooses it."
            : q!.may ? "For everyone watching this box. The size of the HDMI signal itself is set on the source."
            : "Your account may not change it (it needs the permission to change settings).")
        if let q {
            let now = q.levels.indices.contains(q.level) ? q.levels[q.level] : nil
            Choice(all: [nil] + q.levels.indices.map(Optional.some), now: q.auto ? nil : q.level, label: { i in
                if let i { q.levels[i] } else if q.auto, let now { "Automatic (now \(now))" } else { "Automatic" }
            }, choose: m.chooseQuality).disabled(!q.may)
        }
    }
}

private struct MouseTypeSheet: View {
    let m: AppModel

    var body: some View {
        let may = m.stream.control && m.stream.mayMouse
        Title("Mouse type")
        Small(may ? "Changes the box for everyone. The source sees the mouse unplugged and plugged in again."
            : !m.stream.control ? "Take control first to change it." : "Your account may not change it.")
        Choice(all: [false, true], now: m.stream.relative, label: { $0 ? "Relative (like a plugged-in mouse, for almost any source)" : "Absolute (lands where you point, best for a computer)" },
               choose: { m.askMouseType(relative: $0) }).disabled(!may)
        if m.stream.relative, UIDevice.current.userInterfaceIdiom == .pad {
            Toggle("Capture the mouse", isOn: Binding(get: { m.captureMouse }, set: m.chooseCapture)).frame(minHeight: 48)
            Small("For a real mouse and keyboard at this iPad. Ctrl+Alt+M frees the mouse, and Ctrl+Alt+R ends control.")
        }
    }
}

private struct DetailsSheet: View {
    let m: AppModel

    var body: some View {
        let rows = m.details()
        Title("Connection details")
        ForEach(rows, id: \.name) { r in
            VStack(alignment: .leading, spacing: 2) {
                Text(r.name).font(.footnote).foregroundStyle(Look.quiet)
                if r.name == "Certificate" { Fingerprint(of: r.value) } else { Text(r.value).textSelection(.enabled) }
            }
        }
        if let fp = rows.first(where: { $0.name == "Certificate" })?.value {
            Small("The fingerprint of the certificate must match the one on the dashboard of the box.")
            Button("Copy fingerprint") { UIPasteboard.general.string = pretty(fp) }.buttonStyle(Outlined())
        }
    }
}

private struct GesturesSheet: View {
    let m: AppModel

    private var rows: [(String, String)] {
        [("Tap", "Click"), ("Double tap", "Double click"), ("Long press, or tap with two fingers", "Right click"),
         ("Tap with three fingers", "Middle click"), ("Move two fingers up or down", "Turn the wheel")]
            + (m.stream.relative ? [("Move one finger", "Move the pointer, as on a touchpad"), ("Tap, then touch again and move", "Drag"), ("Long press, then move", "Drag")] : [("Move one finger", "Drag")])
    }

    var body: some View {
        Title("Gestures")
        Small("While you control the source:")
        ForEach(rows, id: \.0) { what, does in
            VStack(alignment: .leading, spacing: 2) {
                Text(what)
                Text(does).font(.footnote).foregroundStyle(Look.quiet)
            }
            .accessibilityElement(children: .combine).padding(.vertical, 4)
        }
        Small("While you watch, a double tap turns full screen on or off.")
    }
}
