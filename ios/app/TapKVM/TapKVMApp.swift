import SwiftUI
import WebKit

@main
struct TapKVMApp: App {
    @State private var model: AppModel
    /// Not with the sample boxes.
    private var search: Search?

    init() {
        #if DEBUG
        if let m = Samples.model() {
            _model = State(initialValue: m)
            return
        }
        #endif
        startEngine()
        let (m, s) = (AppModel(engine: Engine.shared, prefs: DevicePrefs(), system: .device), Search())
        s.found = { Engine.shared.ask("found", ["boxes": $0]) }
        s.refused = m.localNetwork
        m.system.lookAgain = s.again
        followSpeaker(m)
        _model = State(initialValue: m)
        search = s
    }

    var body: some Scene { WindowGroup { Root(m: model, search: search) } }
}

struct Root: View {
    let m: AppModel
    let search: Search?
    @Environment(\.scenePhase) private var phase
    /// The sheet that shows. It stays while the sheet slides away.
    @State private var last: Sheet?
    /// The default box opens once, when the app starts.
    @State private var opened = false

    var body: some View {
        Group {
            switch m.screen {
            case .boxes: BoxesScreen(m: m)
            case .viewer(_, let name): ViewerScreen(m: m, name: name)
            case .settings: SettingsScreen(m: m)
            case .about: AboutScreen(m: m)
            case .diagnostics: DiagnosticsScreen(m: m)
            case .permissions(let first): PermissionsScreen(m: m, first: first)
            }
        }
        .tint(Look.primary)
        .overlay(alignment: .bottom) { Note(m: m) }
        .sheet(isPresented: Binding(get: { m.sheet != nil }, set: { if !$0, m.sheet != nil { m.closeSheet() } })) {
            if let s = m.sheet ?? last { SheetBody(m: m, s: s).tint(Look.primary).preferredColorScheme(scheme) }
        }
        .onChange(of: m.sheet) { _, now in if let now { last = now } }
        .fullScreenCover(isPresented: Binding(get: { m.pageLink != nil }, set: { if !$0 { m.closePage() } })) {
            if let link = m.pageLink.flatMap(URL.init) { AdminPage(m: m, link: link).tint(Look.primary) }
        }
        .preferredColorScheme(scheme)
        .onChange(of: m.screen) { look() }
        .onOpenURL { m.code($0.absoluteString, fromOtherApp: true) }
        .onChange(of: phase, initial: true) { _, now in
            Task {
                switch now {
                case .active:
                    m.firstStart()
                    m.watch(true)
                    look()
                    await m.started()
                    if !opened {
                        opened = true
                        await m.openDefault()
                    }
                case .background:
                    m.watch(false)
                    search?.stop()
                    await inBackground { await m.stopped() }
                default: break
                }
            }
        }
        .task(id: m.screen.watching == nil) {
            while !Task.isCancelled {
                await m.poll()
                try? await Task.sleep(for: .milliseconds(m.screen.watching == nil ? 1000 : 250))
            }
        }
    }

    /// iOS asks for the local network at the first search: not before the page that says why.
    private func look() { if m.screen != .permissions(first: true) { search?.start() } }

    private var scheme: ColorScheme? {
        switch m.theme {
        case .auto: nil
        case .light: .light
        case .dark: .dark
        }
    }

    /// iOS gives the app a few seconds more, to keep a recording.
    private func inBackground(_ work: () async -> Void) async {
        let id = UIApplication.shared.beginBackgroundTask()
        await work()
        UIApplication.shared.endBackgroundTask(id)
    }
}

/// A short message. It goes away by itself, or with a tap.
private struct Note: View {
    let m: AppModel

    var body: some View {
        if let t = m.note {
            Text(t).font(.subheadline).foregroundStyle(Look.background).padding(.horizontal, 16).padding(.vertical, 12)
                .background(Color.primary, in: .rect(cornerRadius: 12)).frame(maxWidth: 480).padding(.horizontal, 16).padding(.bottom, 84)
                .onTapGesture { m.noteSeen() }.transition(.opacity)
                .task(id: t) {
                    UIAccessibility.post(notification: .announcement, argument: t)
                    // A long message stays longer.
                    if (try? await Task.sleep(for: .seconds(4 + Double(t.count) / 25))) != nil { m.noteSeen() }
                }
        }
    }
}

/// The admin page of the box inside the app (D185). It goes through the engine, which checks the certificate.
private struct AdminPage: View {
    let m: AppModel
    let link: URL

    var body: some View {
        NavigationStack {
            Web(link: link).ignoresSafeArea(edges: .bottom).navigationTitle("Admin page").navigationBarTitleDisplayMode(.inline)
                .toolbar { ToolbarItem(placement: .topBarLeading) { Button("Close") { m.closePage() } } }
        }
    }

    struct Web: UIViewRepresentable {
        let link: URL

        func makeCoordinator() -> Guard { Guard(link) }

        func makeUIView(context: Context) -> WKWebView {
            let c = WKWebViewConfiguration()
            // Nothing of the page stays on the device.
            c.websiteDataStore = .nonPersistent()
            let v = WKWebView(frame: .zero, configuration: c)
            v.navigationDelegate = context.coordinator
            v.load(URLRequest(url: link))
            return v
        }

        func updateUIView(_ v: WKWebView, context: Context) {}
    }

    /// The page stays on its box: other addresses open in the browser, and only after a tap.
    final class Guard: NSObject, WKNavigationDelegate {
        private let home: URL
        init(_ home: URL) { self.home = home }

        func webView(_ v: WKWebView, decidePolicyFor a: WKNavigationAction) async -> WKNavigationActionPolicy {
            guard let to = a.request.url else { return .cancel }
            if to.host() == home.host(), to.port == home.port, to.scheme == home.scheme { return .allow }
            if a.navigationType == .linkActivated, to.scheme == "https" { await UIApplication.shared.open(to) }
            return .cancel
        }
    }
}
