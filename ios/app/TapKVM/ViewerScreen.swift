import SwiftUI
import UIKit

/// The keys that the keyboard of the device has none of: label, key code, and whether it is held for the next key.
let barKeys: [(label: String, code: String, holds: Bool)] = [
    ("Esc", "Escape", false), ("Enter", "Enter", false), ("Tab", "Tab", false), ("⌫", "Backspace", false), ("Ctrl", "ControlLeft", true), ("Alt", "AltLeft", true), ("Shift", "ShiftLeft", true),
    ("Win", "MetaLeft", true), ("←", "ArrowLeft", false), ("↑", "ArrowUp", false), ("↓", "ArrowDown", false), ("→", "ArrowRight", false),
    ("Del", "Delete", false), ("F1", "F1", false), ("F2", "F2", false), ("F5", "F5", false), ("F12", "F12", false),
]

/// The picture of a box with its controls, as Viewer.kt of the Android app.
struct ViewerScreen: View {
    let m: AppModel
    let name: String
    @State private var keyboard = false

    var body: some View {
        GeometryReader { g in
            // Held wide: the picture takes the whole height, and the bar is over it.
            let wide = g.size.width > g.size.height
            let bars = !m.fullScreen
            VStack(spacing: 0) {
                if bars && !wide { TopBar(m: m, name: name, keyboard: $keyboard, over: false) }
                ZStack {
                    Color.black.ignoresSafeArea(edges: wide || !bars ? .all : .horizontal)
                    PicturePlace(m: m, typing: keyboard).ignoresSafeArea(edges: wide || !bars ? .all : .horizontal)
                    VStack(spacing: 0) {
                        if bars && wide { TopBar(m: m, name: name, keyboard: $keyboard, over: true) }
                        if let r = m.stream.restart { RestartCard(r: r) { Task { await m.postponeRestart() } } }
                        Messages(m: m).frame(maxWidth: .infinity, maxHeight: .infinity)
                        if !bars {
                            if keyboard { KeyboardBar(m: m).clipShape(.rect(cornerRadius: 16)).padding(8) }
                            if m.dock { Dock(m: m, keyboard: $keyboard).padding(12).transition(.move(edge: .bottom).combined(with: .opacity)) }
                        }
                    }
                }
                if bars {
                    ControlBar(m: m)
                    if keyboard { KeyboardBar(m: m) }
                }
            }
        }
        .background(Look.card)
        .animation(.easeOut(duration: 0.2), value: m.dock)
        .statusBarHidden(m.fullScreen).persistentSystemOverlays(m.fullScreen ? .hidden : .automatic)
        // The controls of full screen hide after a few seconds without a touch.
        .task(id: "\(m.dock) \(m.dockTouches) \(m.sheet == nil) \(m.stream.control) \(m.statistics)") {
            if m.dock, (try? await Task.sleep(for: .seconds(4))) != nil { m.hideDock() }
        }
        // Watching needs no touch: without this the device locks, and the stream stops.
        .onChange(of: m.stream.ended == nil, initial: true) { _, live in UIApplication.shared.isIdleTimerDisabled = live }
        .onDisappear { UIApplication.shared.isIdleTimerDisabled = false }
    }
}

private struct Icon: View {
    let name: String
    let icon: String
    let tap: () -> Void

    init(_ name: String, _ icon: String, tap: @escaping () -> Void) { (self.name, self.icon, self.tap) = (name, icon, tap) }

    var body: some View {
        // A bar has room for this size. With larger text, a long touch shows the name in large letters.
        Button(action: tap) { Image(systemName: icon).font(.title3).dynamicTypeSize(...DynamicTypeSize.xLarge).frame(width: 44, height: 44).contentShape(.rect) }
            .accessibilityLabel(name).accessibilityShowsLargeContentViewer { Label(name, systemImage: icon) }
    }
}

private struct TopBar: View {
    let m: AppModel
    let name: String
    @Binding var keyboard: Bool
    let over: Bool

    var body: some View {
        HStack(spacing: 4) {
            Icon("Back to boxes", "chevron.left") { Task { await m.back() } }
            VStack(alignment: .leading, spacing: 0) {
                Text(name).font(.headline)
                Text([m.stream.state, m.stream.route].filter { !$0.isEmpty }.joined(separator: " · ")).font(.caption).opacity(0.8)
            }
            .lineLimit(1).accessibilityElement(children: .combine)
            Spacer(minLength: 4)
            if over, m.stream.sound { Icon(m.muted ? "Unmute" : "Mute", speaker(m.muted)) { m.toggleMute() } }
            Icon(keyboard ? "Hide keys" : "Show keys", keyboard ? "keyboard.chevron.compact.down" : "keyboard") { keyboard.toggle() }
            Icon("Full screen", "arrow.up.left.and.arrow.down.right") { m.toggleFullScreen() }
            Icon("More", "ellipsis.circle") { m.open(.more) }
        }
        .foregroundStyle(over ? Look.onPicture : Color.primary).padding(.horizontal, 4).frame(minHeight: 48)
        .background(over ? AnyShapeStyle(.black.opacity(0.55)) : AnyShapeStyle(Look.card))
    }
}

private struct ControlButton: View {
    let m: AppModel

    var body: some View {
        if m.stream.control {
            Button { m.toggleControl() } label: { Label("Release", systemImage: "lock.open").lineLimit(1) }.buttonStyle(Filled(tonal: true))
        } else {
            Button { m.toggleControl() } label: { Label(takeLabel(m.stream), systemImage: "hand.tap").lineLimit(1) }.buttonStyle(Filled()).disabled(!m.stream.keyboard)
        }
    }
}

/// Take or release the keyboard and mouse, with what the box said.
private struct ControlBar: View {
    let m: AppModel
    @Environment(\.dynamicTypeSize) private var text

    var body: some View {
        // With large text, the words go under the button.
        (text.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 6)) : AnyLayout(HStackLayout(spacing: 12))) {
            ControlButton(m: m)
            Text(m.stream.control ? "You control the keyboard and mouse."
                : m.stream.note.isEmpty ? "You watch. Take control to use the keyboard and mouse." : m.stream.note)
                .font(.footnote).foregroundStyle(Look.quiet).lineLimit(2)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 16).padding(.vertical, 8).background(Look.card)
    }
}

/// Full screen: one floating bar with every control (D177).
private struct Dock: View {
    let m: AppModel
    @Binding var keyboard: Bool

    var body: some View {
        ViewThatFits(in: .horizontal) {
            row
            ScrollView(.horizontal) { row }.scrollIndicators(.hidden)
        }
        .background(.regularMaterial, in: .rect(cornerRadius: 28)).clipShape(.rect(cornerRadius: 28))
    }

    private var row: some View {
        let recording = m.stream.recording != nil
        return HStack(spacing: 4) {
            ControlButton(m: m)
            if m.stream.control {
                Icon(keyboard ? "Hide keys" : "Show keys", keyboard ? "keyboard.chevron.compact.down" : "keyboard") {
                    m.touchDock()
                    keyboard.toggle()
                }
                Icon("Send keys", "command") { m.open(.keys) }
            }
            Icon(m.statistics ? "Hide statistics" : "Statistics", m.statistics ? "chart.bar.fill" : "chart.bar") { m.toggleStatistics() }
            Icon("Save snapshot", "camera") {
                m.touchDock()
                Task { await m.snapshot() }
            }
            Icon(recording ? "Stop recording" : "Start recording", recording ? "stop.circle" : "record.circle") {
                m.touchDock()
                Task { await m.toggleRecording() }
            }
            if m.stream.sound {
                Icon(m.muted ? "Unmute" : "Mute", speaker(m.muted)) {
                    m.touchDock()
                    m.toggleMute()
                }
            }
            Icon("Exit full screen", "arrow.down.right.and.arrow.up.left") { m.toggleFullScreen() }
            Icon("More", "ellipsis.circle") { m.open(.more) }
        }
        .padding(6)
    }
}

/// The text over the picture: the statistics in the corner, a message in the middle.
private struct Messages: View {
    let m: AppModel

    var body: some View {
        ZStack(alignment: .topTrailing) {
            Color.clear.allowsHitTesting(false)
            if let t = textOverPicture(m.stream, statistics: m.statistics) {
                Text(t).font(m.statistics ? .footnote.monospaced() : .callout).foregroundStyle(Look.onPicture)
                    .padding(8).background(.black.opacity(0.66), in: .rect(cornerRadius: 8)).padding(8).frame(maxWidth: 420)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: m.statistics ? .topLeading : .center).allowsHitTesting(false)
            }
            if let seconds = m.stream.recording {
                HStack(spacing: 6) {
                    Circle().fill(.red).frame(width: 10, height: 10)
                    Text("Recording \(clock(seconds))").font(.footnote.monospacedDigit()).foregroundStyle(Look.onPicture)
                }
                .padding(.horizontal, 8).padding(.vertical, 4).background(.black.opacity(0.66), in: .rect(cornerRadius: 8)).padding(8).allowsHitTesting(false)
            }
            if let why = m.stream.ended {
                VStack(alignment: .leading, spacing: 12) {
                    Title("The stream stopped")
                    Small(why)
                    Flow {
                        Button("Reconnect") { Task { await m.reconnect() } }.buttonStyle(Outlined())
                        Button("Back to boxes") { Task { await m.back() } }.buttonStyle(Filled())
                    }
                }
                .padding(20).background(Look.card, in: .rect(cornerRadius: 20)).frame(maxWidth: 420).padding(16)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }
}

/// The box restarts soon, after system updates (D198). The rest of the screen works as before.
private struct RestartCard: View {
    let r: Restart
    let postpone: () -> Void

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) { parts }
            VStack(alignment: .leading, spacing: 8) { parts }
        }
        .padding(.horizontal, 16).padding(.vertical, 8).background(Look.card, in: .rect(cornerRadius: 14)).frame(maxWidth: 420).padding(8)
        .accessibilityElement(children: .contain).accessibilityLabel("The box restarts soon")
    }

    @ViewBuilder private var parts: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(r.text).font(.subheadline.weight(.semibold))
            if !r.reason.isEmpty { Text(r.reason).font(.footnote).foregroundStyle(Look.quiet).lineLimit(2) }
        }
        if r.postpone != .no { Button("Postpone", action: postpone).buttonStyle(Filled(tonal: true)).disabled(r.postpone != .offer) }
    }
}

/// Special keys, held keys and a field that the keyboard of the device types into.
private struct KeyboardBar: View {
    let m: AppModel
    @State private var field = ""
    @FocusState private var typing: Bool

    var body: some View {
        VStack(spacing: 8) {
            HStack(spacing: 8) {
                // What is typed to the box, a password too, is not corrected or learned.
                TextField("Type to the box", text: $field).focused($typing).autocorrectionDisabled().textInputAutocapitalization(.never)
                    .keyboardType(.asciiCapable).submitLabel(.send).modifier(Framed()).accessibilityLabel("Type to the box").onSubmit(send)
                Button("Send", action: send).buttonStyle(Filled()).disabled(field.isEmpty)
            }
            ScrollView(.horizontal) {
                HStack(spacing: 6) {
                    ForEach(barKeys, id: \.code) { k in
                        let on = m.held.contains(k.code)
                        Button(k.label) { if k.holds { m.toggleHeld(k.code) } else { m.key(k.code) } }
                            .buttonStyle(Key(on: on)).accessibilityAddTraits(on ? .isSelected : [])
                    }
                    Button("More keys") { m.open(.keys) }.buttonStyle(Key(on: false))
                }
            }
            .scrollIndicators(.hidden)
        }
        .padding(.horizontal, 12).padding(.vertical, 8).background(Look.card)
        .onAppear { typing = true }
    }

    private func send() {
        if m.sendTyped(field) { field = "" }
        typing = true
    }

    private struct Key: ButtonStyle {
        let on: Bool

        func makeBody(configuration c: Configuration) -> some View {
            c.label.font(.subheadline).padding(.horizontal, 12).frame(minWidth: 44, minHeight: 44)
                .foregroundStyle(on ? Look.onPrimary : Color.primary)
                .background(on ? Look.primary : Look.quiet.opacity(c.isPressed ? 0.35 : 0.15), in: .rect(cornerRadius: 10))
        }
    }
}

/// The picture at its size for the chosen fit. The fingers are the mouse.
private struct PicturePlace: View {
    let m: AppModel
    /// The typing field is open: it has the keyboard.
    let typing: Bool
    @Environment(\.displayScale) private var scale

    var body: some View {
        GeometryReader { g in
            let s = pictureSize(m.fit, place: g.size, picture: CGSize(width: m.stream.width, height: m.stream.height), scale: scale)
            PictureView(m: m, control: m.stream.control, relative: m.stepsOfMouse, steps: m.stream.relative, capture: m.stepsOfMouse && m.sheet == nil, takesKeys: !typing && m.sheet == nil)
                .border(m.stream.control ? Look.primary : .clear, width: 2)
                .frame(width: s.width, height: s.height)
                .position(x: g.size.width / 2, y: g.size.height / 2)
        }
        .clipped()
        .accessibilityElement().accessibilityLabel("The picture of the source")
    }
}

private struct PictureView: UIViewRepresentable {
    let m: AppModel
    let control: Bool
    /// For a real mouse.
    let relative: Bool
    /// For fingers.
    let steps: Bool
    let capture: Bool
    let takesKeys: Bool

    func makeUIView(context: Context) -> Glass { Glass(m) }

    func updateUIView(_ v: Glass, context: Context) {
        v.use(control: control, relative: relative, takesKeys: takesKeys)
        v.fingerSteps = steps
        v.capture = control && capture
    }

    /// The layer with the picture, and the touches on it.
    final class Glass: UIView {
        private let m: AppModel
        private var control = false
        private var relative = false
        private var touch: TouchMouse?
        private var lastTap = -1.0
        private var down: Set<UITouch> = []
        private var long: Task<Void, Never>?
        private var mouse: RealMouse?
        private lazy var captured = CapturedMouse(m) { [weak self] in self?.bounds.size ?? .zero }
        var fingerSteps = false
        var capture = false { didSet { if !capture { captured.leave() } } }
        private lazy var hover = UIHoverGestureRecognizer(target: self, action: #selector(hovered))
        private lazy var wheel = UIPanGestureRecognizer(target: self, action: #selector(turned))
        private lazy var watching = [UITapGestureRecognizer(target: self, action: #selector(tapped)), UITapGestureRecognizer(target: self, action: #selector(twice))]

        init(_ m: AppModel) {
            self.m = m
            super.init(frame: .zero)
            isMultipleTouchEnabled = true
            layer.contentsGravity = .resize
            watching[1].numberOfTapsRequired = 2
            watching[0].require(toFail: watching[1])
            watching.forEach(addGestureRecognizer)
            // The wheel only: a finger or a button never starts this one.
            wheel.allowedScrollTypesMask = .all
            wheel.allowedTouchTypes = []
            for g in [hover, wheel] as [UIGestureRecognizer] {
                g.isEnabled = false
                addGestureRecognizer(g)
            }
            Pictures.shared.layer = layer
        }

        required init?(coder: NSCoder) { nil }

        func use(control: Bool, relative: Bool, takesKeys: Bool) {
            if (control, relative) != (self.control, self.relative) {
                finish(cancelled: true)
                mouse?.gone()
                mouse = nil
            }
            (self.control, self.relative) = (control, relative)
            watching.forEach { $0.isEnabled = !control }
            (hover.isEnabled, wheel.isEnabled) = (control, control)
            if !control { mouse = nil } else if mouse == nil { mouse = RealMouse(m, relative: relative) }
            // The keys of a real keyboard come here, but not while a field has them.
            if takesKeys, window != nil, !isFirstResponder { becomeFirstResponder() }
        }

        override var canBecomeFirstResponder: Bool { true }

        override func resignFirstResponder() -> Bool {
            m.keyboardLost()
            return super.resignFirstResponder()
        }

        private func keys(_ presses: Set<UIPress>, _ down: Bool) -> Set<UIPress> {
            presses.filter { p in
                guard let k = p.key.flatMap({ TapKVM.hardKey($0.keyCode) }) else { return true }
                return !m.hardKey(k, down)
            }
        }

        override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
            let rest = keys(presses, true)
            if !rest.isEmpty { super.pressesBegan(rest, with: event) }
        }

        override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
            let rest = keys(presses, false)
            if !rest.isEmpty { super.pressesEnded(rest, with: event) }
        }

        override func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
            m.keyboardLost()
            super.pressesCancelled(presses, with: event)
        }

        private func moveMouse(_ p: CGPoint, _ held: Int) {
            if captured.active { return }
            mouse?.move(p.x / max(bounds.width, 1), p.y / max(bounds.height, 1), held)
            if p.y >= bounds.height - 2 { m.edge() }
        }

        @objc private func hovered(_ g: UIHoverGestureRecognizer) {
            if g.state == .ended || g.state == .cancelled { mouse?.gone() } else { moveMouse(g.location(in: self), 0) }
        }

        @objc private func turned(_ g: UIPanGestureRecognizer) {
            if !captured.active { mouse?.wheel(g.translation(in: self).y / 24) }
            g.setTranslation(.zero, in: self)
        }

        /// The touches of a real mouse go to `RealMouse`; the answer is those of fingers.
        private func fingers(_ touches: Set<UITouch>, _ event: UIEvent?, up: Bool = false) -> Set<UITouch> {
            if let t = touches.first(where: { $0.type == .indirectPointer }) {
                moveMouse(t.location(in: self), up ? 0 : buttons(event?.buttonMask ?? .primary))
                // After the click: its button is up again.
                if up, capture { captured.take(window) }
            }
            return touches.filter { $0.type != .indirectPointer }
        }

        @objc private func tapped(_ g: UITapGestureRecognizer) {
            let p = g.location(in: self)
            m.tap(p.x / max(bounds.width, 1), p.y / max(bounds.height, 1))
        }

        @objc private func twice() { m.toggleFullScreen() }

        override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
            if !control { return super.touchesBegan(touches, with: event) }
            let touches = fingers(touches, event)
            if touches.isEmpty { return }
            if touch == nil {
                let now = event?.timestamp ?? 0
                touch = TouchMouse(m, relative: fingerSteps, size: bounds.size, again: lastTap >= 0 && now - lastTap < 0.3)
                long = Task { [weak self] in
                    try? await Task.sleep(for: .milliseconds(500))
                    guard let self, !Task.isCancelled, let t = self.touch, t.waits else { return }
                    t.longPress()
                    UIImpactFeedbackGenerator(style: .medium).impactOccurred()
                }
            }
            down.formUnion(touches)
            tell()
        }

        override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) { if control, !fingers(touches, event).isEmpty { tell() } }

        override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
            let touches = fingers(touches, event, up: true)
            if touches.isEmpty { return }
            down.subtract(touches)
            if down.isEmpty { finish(cancelled: false, at: event?.timestamp ?? 0) } else { tell() }
        }

        override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
            let touches = fingers(touches, event, up: true)
            if touches.isEmpty { return }
            down.subtract(touches)
            if down.isEmpty { finish(cancelled: true) }
        }

        /// Also when the viewer closes or control ends: no button stays pressed.
        override func willMove(toWindow w: UIWindow?) {
            super.willMove(toWindow: w)
            if w == nil {
                finish(cancelled: true)
                captured.leave()
                mouse?.gone()
                m.keyboardLost()
            }
        }

        private func tell() { touch?.fingers(down.map { $0.location(in: self) }) }

        private func finish(cancelled: Bool, at: Double = 0) {
            long?.cancel()
            lastTap = touch?.end(cancelled: cancelled) == true ? at : -1
            touch = nil
            down = []
        }
    }
}
