import Foundation
import Observation

enum Theme: String, CaseIterable {
    case auto = "Auto", light = "Light", dark = "Dark"
}

/// How the picture fills its place.
enum Fit: String, CaseIterable {
    case stretch = "Stretch to window"
    case whole = "Fit to window"
    case crop = "Fill window (crop)"
    case actual = "Actual size (1:1)"
}

enum Decoding: String, CaseIterable {
    case automatic = "Automatic", hardware = "Hardware", software = "Software"
}

enum Screen: Equatable {
    case boxes
    case viewer(address: String, name: String)
    case settings, about, diagnostics
    /// What iOS allows the app (D228). `first`: before the first use, with the reasons.
    case permissions(first: Bool)

    /// The address of the box in the viewer.
    var watching: String? {
        if case .viewer(let address, _) = self { address } else { nil }
    }
}

/// What the app asks a box about its admin page (D185).
enum PageAsk { case open, turnOn, turnOff }

struct Trust: Equatable {
    var address: String
    /// `nil` while the box is asked.
    var contact: Result<Contact, Failure>?
}

struct SignIn: Equatable {
    var address: String
    var name: String
    var busy = false
    var error: String?
}

struct Pairing: Equatable {
    var text: String
    var link: PairLink
    var busy = false
    var error: String?
    var fromOtherApp = false
    var number = ""
}

struct Edit: Equatable {
    var address: String
    var name: String
    var tunnel: Bool
    var error: String?
}

struct Page: Equatable {
    var address: String
    var name: String
    var error: String?
}

struct PageConfirm: Equatable {
    var address: String
    var name: String
    var ask: PageAsk
    var code: Bool
    var busy = false
    var error: String?
    var from: Page?
}

/// A question before something that the source feels at once.
struct Question: Equatable {
    var title: String
    var text: String
    var ok: String
    var call: String
    var arguments: [String: String] = [:]
    var index = 0
}

enum Sheet: Equatable {
    /// First contact: the certificate to accept.
    case trust(Trust)
    case signIn(SignIn)
    case pair(Pairing)
    case edit(Edit)
    case remove(address: String, name: String)
    case add, scan, more, keys, typeText, pictureSize, videoDecoding, sound, shareDiagnostics, streamQuality, mouseType, macros, power, details, gestures
    case page(Page)
    case confirm(PageConfirm)
    case ask(Question)
}

/// Settings that this device keeps (UserDefaults, or a dictionary in the tests).
protocol Prefs: AnyObject {
    func get(_ key: String) -> String
    func put(_ key: String, _ value: String)
}

final class DevicePrefs: Prefs {
    func get(_ key: String) -> String { UserDefaults.standard.string(forKey: key) ?? "" }
    func put(_ key: String, _ value: String) { UserDefaults.standard.set(value, forKey: key) }
}

/// What the model needs from iOS. The tests replace these functions.
@MainActor
struct System {
    /// Take the speaker, and give it back. `false`: a call has it.
    var takeSpeaker: () -> Bool = { true }
    var leaveSpeaker: () -> Void = {}
    /// Copy a complete recording to Photos. The answer is the reason why not, or nil.
    var keepVideo: (String) async -> String? = { _ in nil }
    /// Save what the viewer shows under this name. The answer is the reason why not, or nil.
    var keepPicture: (String) async -> String? = { _ in nil }
    var now: () -> Date = { Date() }
    /// Look for boxes on this network again.
    var lookAgain: () -> Void = {}
}

let takeControlFirst = "Take control first."
let usePairingCode = "To add a box over the internet, scan its pairing code from the box's admin page."

/// The state of the app and what each tap does, as AppModel.kt of the Android app. The
/// screens draw this. The tests use it with a stand-in for the engine.
@MainActor @Observable
final class AppModel {
    @ObservationIgnored let engine: EngineApi
    @ObservationIgnored let prefs: Prefs
    @ObservationIgnored var system: System

    private(set) var screen = Screen.boxes
    private(set) var sheet: Sheet?
    private(set) var boxes: [SavedBox] = []
    private(set) var nearby: [Found] = []
    private(set) var stream = StreamInfo()
    /// A short message under the list or over the picture.
    private(set) var note: String?
    private(set) var theme: Theme
    private(set) var fit: Fit
    private(set) var decoding: Decoding
    /// An admin of the open box can see what this device is and how the stream plays (D259). Only after
    /// the person allows it, for each box (D263). The choice of 1.7.1 for all boxes does not count.
    private(set) var shareDetails = false
    private(set) var statistics = false
    private(set) var fullScreen = false
    private(set) var dock = false
    /// Modifier keys held for the next key.
    private(set) var held: [String] = []
    private(set) var muted = false
    private(set) var volume = 100
    /// What each signed-in box says about its admin page. A box that is missing is being asked.
    private(set) var pages: [String: Result<PageStatus, Failure>] = [:]
    /// The box that is asked to open its page or to change the switch.
    private(set) var pageBusy: String?
    /// The admin page that the app shows now.
    private(set) var pageLink: String?
    private(set) var dockTouches = 0
    private(set) var networkOff = false
    /// The box that opens at the start, by its certificate. Empty: the list.
    private var defaultKey = ""

    /// The relative mouse type captures a real mouse at an iPad (D274).
    private(set) var captureMouse = true

    @ObservationIgnored private var keysDown: Set<String> = []
    /// The key of the shortcut that gave control back: its release is not for the source.
    @ObservationIgnored private var released: String?

    @ObservationIgnored private var hasSpeaker = false
    @ObservationIgnored private var reopen: Screen?
    @ObservationIgnored private var pageAsked: [String: UUID] = [:]
    @ObservationIgnored private var restX = 0.0
    @ObservationIgnored private var restY = 0.0

    init(engine: EngineApi, prefs: Prefs, system: System = System()) {
        self.engine = engine
        self.prefs = prefs
        self.system = system
        defaultKey = prefs.get("default-box")
        theme = Theme(rawValue: prefs.get("theme")) ?? .auto
        captureMouse = prefs.get("capture-mouse") != "no"
        fit = Fit(rawValue: prefs.get("fit")) ?? .stretch
        decoding = Decoding(rawValue: prefs.get("decoding")) ?? .automatic
        engine.ask("videoDecoding", ["choice": decoding.rawValue])
    }

    /// A call that waits on the network, away from the main thread.
    private func away(_ name: String, _ arguments: [String: String] = [:], on: Bool? = nil) async -> String {
        let e = engine
        return await withCheckedContinuation { c in
            DispatchQueue.global(qos: .userInitiated).async {
                var a: [String: Any] = arguments
                if let on { a["on"] = on }
                c.resume(returning: e.call(name, a))
            }
        }
    }

    /// Change the sheet. A pairing that the person leaves must not add its box later.
    private func show(_ next: Sheet?) {
        if next != nil { keyboardLost() }
        if case .pair(let p) = sheet, p.busy {
            var same = false
            if case .pair(let n) = next { same = n.number == p.number }
            if !same { engine.ask("newPairing") }
        }
        sheet = next
    }

    // MARK: the list

    /// Read the saved boxes and the stream again: each second on the list, more often in the viewer.
    func poll() async {
        boxes = Read.boxes(engine.ask("boxes"))
        let saved = Set(boxes.map { addressKey($0.address) })
        nearby = Read.found(engine.ask("nearby")).filter { !saved.contains(addressKey($0.address)) }
        if screen.watching != nil {
            let recorded = stream.recording != nil
            let had = stream.control
            stream = Read.stream(engine.ask("stream"))
            if had, !stream.control { keysDown = [] }
            if !stream.say.isEmpty { note = stream.say }
            // It ended by itself, for example on a full device: the message says why, and what is there is kept.
            if recorded, stream.recording == nil { await keepRecordings(stream.say) }
            followSound()
        }
        if case .page(let p) = sheet { await followBox(p) }
    }

    func watch(_ on: Bool) { engine.ask("watch", ["on": on && screen == .boxes]) }
    func refresh() {
        engine.ask("refresh")
        system.lookAgain()
    }

    /// iOS refuses the local network: the list says so, because no box there can be reached.
    func localNetwork(refused: Bool) { networkOff = refused }
    func say(_ text: String) { note = text }
    func noteSeen() { note = nil }
    func open(_ s: Sheet) { show(s) }

    func closeSheet() {
        if case .confirm(let c) = sheet { show(c.from.map(Sheet.page)) } else { show(nil) }
    }

    // MARK: adding a box

    /// Add by address: ask the box for its certificate, then show it to accept.
    func add(_ address: String) async {
        let a = address.trimmingCharacters(in: .whitespacesAndNewlines)
        if a.isEmpty { return }
        show(nil)
        if boxes.contains(where: { addressKey($0.address) == addressKey(a) }) {
            note = "This box is already on the list."
            return
        }
        show(.trust(Trust(address: a)))
        let r = Read.contact(await away("contact", ["address": a]))
        if case .trust(let t) = sheet, t.address == a { show(.trust(Trust(address: a, contact: r))) }
    }

    func accept() async {
        guard case .trust(let t) = sheet, case .success(let c) = t.contact, !c.differs else { return }
        let refused = engine.ask("trust", ["address": t.address, "name": c.name, "fingerprint": c.fingerprint])
        if !refused.isEmpty {
            // A saved box with another certificate: never trusted again from here (D177).
            show(nil)
            note = refused
            return
        }
        await poll()
        note = "\(c.name) added and its certificate pinned. Sign in next."
        show(.signIn(SignIn(address: t.address, name: c.name)))
    }

    func signIn(user: String, password: String, code: String) async {
        let u = user.trimmingCharacters(in: .whitespaces)
        guard case .signIn(var s) = sheet, !s.busy, !u.isEmpty, !password.isEmpty else { return }
        (s.busy, s.error) = (true, nil)
        show(.signIn(s))
        let err = await away("signIn", ["address": s.address, "user": u, "password": password, "code": code.trimmingCharacters(in: .whitespaces)])
        await signedIn(s, err)
    }

    /// Sign in with the 6 digits of a pairing code, in place of a name and a password.
    func pairCode(_ code: String) async {
        guard case .signIn(var s) = sheet, !s.busy, code.count == 6 else { return }
        (s.busy, s.error) = (true, nil)
        show(.signIn(s))
        await signedIn(s, await away("pairCode", ["address": s.address, "code": code]))
    }

    private func signedIn(_ asked: SignIn, _ err: String) async {
        guard case .signIn(let now) = sheet, now.address == asked.address else { return }
        if err.isEmpty {
            show(nil)
            note = "Signed in to \(asked.name)."
            await poll()
        } else {
            show(.signIn(SignIn(address: asked.address, name: asked.name, error: err)))
        }
    }

    // MARK: the start (D232)

    private func key(of b: SavedBox) -> String { b.certificate.isEmpty ? b.address : b.certificate }

    /// The box that opens when the app starts.
    var defaultBox: SavedBox? { boxes.first { !defaultKey.isEmpty && key(of: $0) == defaultKey } }

    func chooseDefault(_ b: SavedBox?) {
        defaultKey = b.map(key(of:)) ?? ""
        prefs.put("default-box", defaultKey)
    }

    /// At the start of the app: the default box, full screen. It only shows: *Take control* is a tap.
    func openDefault() async {
        await poll()
        guard screen == .boxes, sheet == nil, let b = defaultBox else { return }
        open(b)
        if screen.watching != nil { (fullScreen, dock) = (true, true) }
    }

    // MARK: a real keyboard and mouse (D233)

    /// A real mouse sends movements, and not places.
    var stepsOfMouse: Bool { stream.relative && captureMouse }

    func chooseCapture(_ on: Bool) {
        captureMouse = on
        prefs.put("capture-mouse", on ? "" : "no")
    }

    /// A key of a real keyboard in the viewer. `true`: it is for the source, and iOS does nothing with it.
    /// Ctrl+Alt+C takes control and Ctrl+Alt+R gives it back, as in the desktop client. With the
    /// relative mouse type, Ctrl+Alt+M frees the mouse or captures it.
    func hardKey(_ code: String, _ pressed: Bool) -> Bool {
        guard screen.watching != nil, sheet == nil else { return false }
        let again = keysDown.contains(code)
        if pressed { keysDown.insert(code) } else { keysDown.remove(code) }
        let ctrlAlt = keysDown.contains { $0.hasPrefix("Control") } && keysDown.contains { $0.hasPrefix("Alt") }
        if !stream.control {
            guard pressed, ctrlAlt, code == "KeyC", stream.keyboard else { return false }
            if !again { engine.ask("control", ["take": true]) }
            return true
        }
        if pressed, ctrlAlt, code == "KeyR" {
            keyboardLost()
            engine.ask("control", ["take": false])
            released = code
            return true
        }
        if pressed, ctrlAlt, code == "KeyM", stream.relative {
            keyboardLost()
            chooseCapture(!captureMouse)
            say(captureMouse ? "Click the picture to capture the mouse." : "The mouse is free. Ctrl+Alt+M captures it again.")
            released = code
            return true
        }
        if !pressed, released == code {
            released = nil
            return true
        }
        // The source repeats a key that stays down.
        if !pressed || !again { engine.ask("hold", ["code": code, "down": pressed]) }
        return true
    }

    /// Another window has the keyboard now, or the viewer closes: no key stays down on the source.
    func keyboardLost() {
        if keysDown.isEmpty { return }
        keysDown = []
        if stream.control { engine.ask("keysUp") }
    }

    func at(_ x: Double, _ y: Double, _ buttons: Int) { if stream.control { point(x, y, buttons) } }

    func by(_ dx: Double, _ dy: Double, _ buttons: Int) { if stream.control { moveWith(dx, dy, buttons) } }

    func turn(_ x: Double, _ y: Double, _ buttons: Int, _ steps: Int) {
        if !stream.control { return }
        if stream.relative { step(0, 0, buttons, steps) } else { point(x, y, buttons, steps) }
    }

    /// In full screen, a real mouse shows the controls at the lower edge.
    func edge() {
        if !fullScreen { return }
        dock = true
        touchDock()
    }

    // MARK: pairing

    /// A code from the camera, a picture or a link. `fromOtherApp`: the sheet asks to check it first.
    func code(_ text: String, fromOtherApp: Bool = false) {
        // The pairing with this code runs already.
        if case .pair(let p) = sheet, p.busy, p.text == text { return }
        switch Read.pairLink(engine.ask("pairLink", ["text": text])) {
        case .success(let l): show(.pair(Pairing(text: text, link: l, fromOtherApp: fromOtherApp)))
        case .failure(let e): note = e.text
        }
    }

    func pair() async {
        guard case .pair(var p) = sheet, !p.busy else { return }
        let number = engine.ask("newPairing")
        (p.busy, p.error, p.number) = (true, nil, number)
        show(.pair(p))
        let r = Read.paired(await pairAway(p.text, engine.ask("deviceName"), Int(number) ?? 0))
        if case .success(.stopped(let box)) = r {
            note = "The pairing with \(box) was stopped. This device can be on the list of devices of the box."
            return
        }
        // The number, not the code: the same code can be used again while this one still ran.
        guard case .pair(let now) = sheet, now.number == number else { return }
        switch r {
        case .success(.done(let name)):
            show(nil)
            note = "Paired with \(name)."
            await poll()
        case .failure(let e):
            (p.busy, p.error) = (false, e.text)
            show(.pair(p))
        case .success(.stopped): break
        }
    }

    private func pairAway(_ text: String, _ device: String, _ number: Int) async -> String {
        let e = engine
        return await withCheckedContinuation { c in
            DispatchQueue.global(qos: .userInitiated).async { c.resume(returning: e.call("pair", ["text": text, "device": device, "number": number])) }
        }
    }

    // MARK: editing

    func edit(_ b: SavedBox) { show(.edit(Edit(address: b.address, name: b.name, tunnel: b.tunnel))) }

    func saveEdit(name: String, tunnel: String) async {
        guard case .edit(var e) = sheet else { return }
        let n = name.trimmingCharacters(in: .whitespaces)
        let err = n.isEmpty ? "Give the box a name."
            : engine.ask("edit", ["address": e.address, "name": n, "tunnel": tunnel.trimmingCharacters(in: .whitespaces)])
        if !err.isEmpty {
            e.error = err
            show(.edit(e))
            return
        }
        show(nil)
        note = "Saved \(n)."
        await poll()
    }

    func remove() async {
        guard case .remove(let address, let name) = sheet else { return }
        engine.ask("remove", ["address": address])
        prefs.put("sound " + addressKey(address), "")
        prefs.put("fit " + addressKey(address), "")
        prefs.put("diagnostics " + addressKey(address), "")
        if defaultBox?.address == address { chooseDefault(nil) }
        show(nil)
        note = "Removed \(name)."
        await poll()
    }

    // MARK: the viewer

    func open(_ b: SavedBox) {
        if !b.signedIn { return show(.signIn(SignIn(address: b.address, name: b.name))) }
        soundOf(b.address)
        shareOf(b.address)
        fit = Fit(rawValue: prefs.get("fit " + addressKey(b.address))) ?? Fit(rawValue: prefs.get("fit")) ?? .stretch
        let err = engine.ask("open", ["address": b.address])
        if !err.isEmpty {
            note = err
            return
        }
        engine.ask("watch", ["on": false])
        (stream, held, screen) = (StreamInfo(), [], .viewer(address: b.address, name: b.name))
    }

    /// Close the stream and open it again. A recording ends and is kept.
    func reconnect() async {
        guard let address = screen.watching else { return }
        show(nil)
        let recorded = stream.recording != nil
        let err = engine.ask("open", ["address": address])
        if recorded { await keepRecordings() }
        (stream, held) = (StreamInfo(), [])
        if !err.isEmpty { note = err }
        await poll()
    }

    func toggleControl() {
        engine.ask("control", ["take": !stream.control])
        show(nil)
    }

    /// Do `f` in control, else say what is missing.
    private func inControl(_ f: () -> Void) {
        if stream.control { f() } else { note = takeControlFirst }
    }

    /// A tap while watching. In control, the fingers are the mouse.
    func tap(_ x: Double, _ y: Double) {
        if stream.control { return click(x, y, 1) }
        if fullScreen {
            dock.toggle()
            touchDock()
            return
        }
        note = takeControlFirst
    }

    func key(_ code: String) {
        inControl {
            engine.ask("key", ["code": code, "held": held])
            held = []
        }
    }

    func toggleHeld(_ code: String) {
        if let i = held.firstIndex(of: code) { held.remove(at: i) } else { held.append(code) }
    }

    /// *Send* beside the typing field: the whole text goes to the source. `false`: it did not go, and the field keeps it.
    func sendTyped(_ text: String) -> Bool {
        // *Send* on the keyboard in an empty field is Enter, as in a console.
        inControl { if text.isEmpty { engine.ask("key", ["code": "Enter", "held": held]) } else { engine.ask("typed", ["text": text, "held": held]) } }
        if stream.control { held = [] }
        return stream.control
    }

    func sendText(_ t: String) {
        show(nil)
        if !t.isEmpty { inControl { engine.ask("text", ["text": t]) } }
    }

    func specialKeys() -> [String] { Read.strings(engine.ask("specialKeys")) }

    func sendSpecial(_ i: Int) {
        show(nil)
        inControl {
            let keys = specialKeys()
            if keys.indices.contains(i), keys[i] == "Ctrl+Alt+Del" {
                show(.ask(Question(title: "Send Ctrl+Alt+Del?", text: "On a PC at the firmware screen or a Linux console this restarts it at once.",
                                   ok: "Send", call: "sendSpecial", index: i)))
            } else {
                engine.ask("sendSpecial", ["index": i])
            }
        }
    }

    /// *Yes* to a question.
    func confirmed() {
        guard case .ask(let q) = sheet else { return }
        show(nil)
        engine.ask(q.call, q.call == "sendSpecial" ? ["index": q.index] : q.arguments)
    }

    func playMacro(_ name: String) {
        show(nil)
        inControl { engine.ask("playMacro", ["name": name]) }
    }

    func rehome() {
        show(nil)
        engine.ask("rehome")
    }

    func wake() {
        show(nil)
        engine.ask("power", ["action": "wake"])
    }

    func askPowerButton() {
        show(.ask(Question(
            title: "Press the power button?",
            text: "The box presses the source's power button briefly: a running computer usually shuts down or sleeps, one that is off starts.",
            ok: "Press it", call: "power", arguments: ["action": "press"])))
    }

    /// `nil`: *Automatic*.
    func chooseQuality(_ level: Int?) {
        show(nil)
        engine.ask("tune", ["quality": level.map(String.init) ?? "auto"])
    }

    func askMouseType(relative: Bool) {
        if relative == stream.relative { return show(nil) }
        let again = "The source sees the keyboard and mouse unplugged and plugged in again, and you take control again."
        show(.ask(relative
            ? Question(title: "Present a relative mouse?",
                       text: "For sources that ignore an absolute pointer (DVRs, some phones, consoles and firmware screens). \(again) The picture is then a touchpad. It changes the box for everyone.",
                       ok: "Change", call: "tune", arguments: ["mouse": "relative"])
            : Question(title: "Present an absolute mouse?",
                       text: "The pointer lands exactly where you point. \(again) It changes the box for everyone.",
                       ok: "Change", call: "tune", arguments: ["mouse": "absolute"])))
    }

    func details() -> [(name: String, value: String)] { Read.details(engine.ask("details")) }
    func diagnostics() -> String { engine.ask("diagnostics") }

    func newPicture() {
        engine.ask("keyframe")
        show(nil)
    }

    func postponeRestart() async {
        engine.ask("postponeRestart")
        await poll()
    }

    func chooseFit(_ f: Fit) {
        fit = f
        // Each box keeps its own, as in the desktop client.
        prefs.put(screen.watching.map { "fit " + addressKey($0) } ?? "fit", f.rawValue)
        show(nil)
    }

    func toggleStatistics() { statistics.toggle() }

    // MARK: the fingers as the mouse (D229)

    private func point(_ x: Double, _ y: Double, _ buttons: Int, _ wheel: Int = 0) {
        engine.ask("pointer", ["x": x, "y": y, "buttons": buttons, "wheel": wheel])
    }

    private func step(_ dx: Int, _ dy: Int, _ buttons: Int, _ wheel: Int = 0) {
        engine.ask("moved", ["dx": dx, "dy": dy, "buttons": buttons, "wheel": wheel])
    }

    func click(_ x: Double, _ y: Double, _ button: Int) {
        if !stream.control { return }
        // In full screen, a click also brings the controls back.
        if fullScreen {
            dock = true
            touchDock()
        }
        for b in [button, 0] { if stream.relative { step(0, 0, b) } else { point(x, y, b) } }
    }

    func drag(_ x: Double, _ y: Double, held: Bool) {
        if stream.control { point(x, y, held ? 1 : 0) }
    }

    /// Whole pixels go out, and the rest waits: a slow finger moves the pointer too.
    func moveBy(_ dx: Double, _ dy: Double, held: Bool) {
        if stream.control { moveWith(dx, dy, held ? 1 : 0) }
    }

    private func moveWith(_ dx: Double, _ dy: Double, _ buttons: Int) {
        restX += dx * Double(stream.width)
        restY += dy * Double(stream.height)
        let (px, py) = (restX.rounded(.towardZero), restY.rounded(.towardZero))
        restX -= px
        restY -= py
        step(Int(px), Int(py), buttons)
    }

    func wheel(_ x: Double, _ y: Double, _ steps: Int) {
        if !stream.control { return }
        if stream.relative { step(0, 0, 0, steps) } else { point(x, y, 0, steps) }
    }

    // MARK: sound (D226)

    private func soundOf(_ address: String) {
        let kept = prefs.get("sound " + addressKey(address)).split(separator: " ")
        volume = min(max(kept.first.flatMap { Int($0) } ?? 100, 0), 100)
        muted = kept.contains("muted")
        playSound()
    }

    private func keepSound() {
        if let a = screen.watching { prefs.put("sound " + addressKey(a), muted ? "\(volume) muted" : "\(volume)") }
    }

    private func playSound() { engine.ask("sound", ["on": !muted && volume > 0, "volume": volume]) }

    func toggleMute() {
        muted.toggle()
        // Sound at volume 0 is no sound.
        if !muted, volume == 0 { volume = 50 }
        if muted { giveSpeakerBack() }
        playSound()
        keepSound()
    }

    /// The slider. While it moves (`done` is false), the choice is not saved.
    func changeVolume(_ to: Int, done: Bool) {
        volume = min(max(to, 0), 100)
        muted = false
        playSound()
        if done { keepSound() }
    }

    enum Focus { case gained, paused, lost, unplugged }

    /// iOS changed who can play.
    func focus(_ f: Focus) {
        if !hasSpeaker { return }
        switch f {
        case .gained: playSound()
        case .paused: engine.ask("sound", ["on": false, "volume": volume])
        case .lost: quiet("Another app plays now. The sound of the box is muted.")
        case .unplugged: quiet("The headphones are out. The sound of the box is muted.")
        }
    }

    /// Muted for this stream only: the choice of the person is not changed.
    private func quiet(_ why: String) {
        giveSpeakerBack()
        muted = true
        playSound()
        note = why
    }

    private func giveSpeakerBack() {
        if hasSpeaker { system.leaveSpeaker() }
        hasSpeaker = false
    }

    /// The app takes the speaker only when the box really sends sound: a silent stream does not stop music.
    private func followSound() {
        if stream.playing, !muted, !hasSpeaker {
            hasSpeaker = system.takeSpeaker()
            if !hasSpeaker { quiet("The device is in use for a call. The sound of the box is muted.") }
        }
    }

    // MARK: snapshots and recordings (D227)

    func snapshot() async {
        show(nil)
        if stream.width == 0 || stream.height == 0 {
            note = "No picture to save yet."
            return
        }
        let why = await system.keepPicture(captureName(system.now()))
        note = why.map { "The snapshot is not saved: \($0)" } ?? "Snapshot saved in Photos."
    }

    func toggleRecording() async {
        show(nil)
        if stream.recording != nil { return await keepRecordings() }
        let err = engine.ask("record", ["name": captureName(system.now())])
        if err.isEmpty { await poll() } else { note = err }
    }

    /// End the recording and copy what is complete to Photos. What does not go there stays for the next time.
    private func keepRecordings(_ why: String = "") async {
        stream.recording = nil
        let r = Read.recorded(await away("stopRecording"))
        var failed: String?
        for f in r.files {
            let e = await system.keepVideo(f)
            failed = failed ?? e
        }
        if let failed {
            note = "The recording is not in Photos yet: \(failed) TapKVM tries again at its next start."
        } else if !r.error.isEmpty {
            note = r.error
        } else if !r.files.isEmpty {
            note = (why.isEmpty ? "" : why + " ") + "Recording saved in Photos" + (r.sound == false ? " (no sound came)." : ".")
        }
    }

    // MARK: full screen (D177)

    func toggleFullScreen() {
        fullScreen.toggle()
        dock = fullScreen
        show(nil)
    }

    func touchDock() { dockTouches += 1 }

    /// No touch on the controls for a few seconds: they hide, but not while a sheet is open.
    func hideDock() { if sheet == nil { dock = false } }

    // MARK: background

    /// The app goes to the background: give back control and stop the stream.
    func stopped() async {
        guard screen.watching != nil else { return }
        reopen = screen
        if stream.control { engine.ask("control", ["take": false]) }
        engine.ask("close")
        giveSpeakerBack()
        if stream.recording != nil { await keepRecordings() }
    }

    /// The app comes back: the stream that was open starts again.
    func started() async {
        // A recording that iOS cut off when it ended the app.
        await keepRecordings()
        guard let was = reopen, let address = was.watching else { return }
        reopen = nil
        if screen != was { return }
        soundOf(address)
        shareOf(address)
        let err = engine.ask("open", ["address": address])
        if err.isEmpty {
            stream = StreamInfo()
        } else {
            note = err
            screen = .boxes
            watch(true)
        }
    }

    // MARK: the admin page (D185)

    /// The options of the admin page of a box. The box is asked now, and not again while they show.
    func pageOptions(_ b: SavedBox) async {
        show(.page(Page(address: b.address, name: b.name)))
        pages[b.address] = nil
        let question = UUID()
        pageAsked[b.address] = question
        let r = Read.pageStatus(await away("adminPage", ["address": b.address]))
        // Only the answer to the last question counts.
        if pageAsked[b.address] == question { pages[b.address] = r }
    }

    /// The box of the open options has a new address (D192), or is gone. A running question ends first.
    private func followBox(_ p: Page) async {
        if pageBusy == p.address || boxes.contains(where: { $0.address == p.address }) { return }
        let same = boxes.filter { $0.name == p.name && $0.signedIn }
        if same.count == 1 { await pageOptions(same[0]) } else { show(nil) }
    }

    func openPage(_ p: Page) async { await askPage(p.address, p.name, .open, "", "") }
    func setPageRemote(_ p: Page, _ on: Bool) async { await askPage(p.address, p.name, on ? .turnOn : .turnOff, "", "") }

    func confirmPage(_ answer: String) async {
        guard case .confirm(var c) = sheet, !answer.trimmingCharacters(in: .whitespaces).isEmpty, pageBusy == nil else { return }
        (c.busy, c.error) = (true, nil)
        show(.confirm(c))
        await askPage(c.address, c.name, c.ask, c.code ? "code" : "password", answer)
    }

    private func askPage(_ address: String, _ name: String, _ ask: PageAsk, _ kind: String, _ answer: String) async {
        if pageBusy != nil { return }
        pageBusy = address
        let from = screen
        var options: Page?
        if case .page(var p) = sheet {
            p.error = nil
            options = p
            show(.page(p))
        }
        let arguments = ["address": address, "kind": kind, "answer": answer]
        let r = Read.page(ask == .open ? await away("adminPageOpen", arguments) : await away("adminPageRemote", arguments, on: ask == .turnOn))
        pageBusy = nil
        var confirm: PageConfirm?
        if case .confirm(let c) = sheet { confirm = c }
        // The person went on to something else, or closed the sheet: nothing opens now.
        let waits = screen == from && (kind.isEmpty ? sheet == options.map(Sheet.page) : confirm?.address == address && confirm?.ask == ask)
        switch r {
        case .failure(let e):
            if waits, var c = confirm {
                (c.busy, c.error) = (false, e.text)
                show(.confirm(c))
            } else if case .page(var p) = sheet, p.address == address {
                p.error = e.text
                show(.page(p))
            } else {
                note = sheet == nil ? e.text : "\(name): \(e.text)"
            }
        case .success(.link(let url)):
            if waits {
                show(nil)
                engine.ask("watch", ["on": false])
                pageLink = url
            } else {
                engine.ask("adminPageClose")
            }
        case .success(.remote(let on)):
            if waits { show((confirm?.from ?? options).map(Sheet.page)) }
            note = "The admin page over the internet is \(on ? "on" : "off")."
            // The switch as the box says it is now. An older answer does not change it back.
            if case .success(var s) = pages[address] {
                pageAsked[address] = nil
                s.remote = on
                pages[address] = .success(s)
            }
        case .success(.confirm(let code, let why)):
            if waits { show(.confirm(PageConfirm(address: address, name: name, ask: ask, code: code, error: why, from: confirm?.from ?? options))) }
        }
    }

    func closePage() {
        if pageLink == nil { return }
        pageLink = nil
        engine.ask("adminPageClose")
        watch(true)
    }

    // MARK: the rest

    func show(_ page: Screen) {
        screen = page
        watch(true)
    }

    /// The first start: say what the permissions are for, before iOS asks (D228).
    func firstStart() {
        if screen == .boxes, prefs.get("permissions-seen") != "yes" { screen = .permissions(first: true) }
    }

    func chooseTheme(_ t: Theme) {
        theme = t
        prefs.put("theme", t.rawValue)
    }

    private func shareOf(_ address: String) {
        shareDetails = prefs.get("diagnostics " + addressKey(address)) == "yes"
        engine.ask("shareDetails", ["on": shareDetails])
    }

    func chooseShareDetails(_ on: Bool) {
        guard let a = screen.watching else { return }
        shareDetails = on
        prefs.put("diagnostics " + addressKey(a), on ? "yes" : "")
        engine.ask("shareDetails", ["on": on])
    }

    func chooseDecoding(_ d: Decoding) {
        decoding = d
        prefs.put("decoding", d.rawValue)
        engine.ask("videoDecoding", ["choice": d.rawValue])
        show(nil)
    }

    /// Back from a screen or a sheet.
    func back() async {
        if sheet != nil { return closeSheet() }
        if pageLink != nil { return closePage() }
        if fullScreen {
            (fullScreen, dock) = (false, false)
            return
        }
        switch screen {
        case .boxes: return
        case .viewer:
            engine.ask("close")
            giveSpeakerBack()
            if stream.recording != nil { await keepRecordings() }
            screen = .boxes
        case .settings: screen = .boxes
        case .permissions(first: true):
            prefs.put("permissions-seen", "yes")
            screen = .boxes
        case .about, .diagnostics, .permissions: screen = .settings
        }
        watch(true)
        await poll()
    }
}

/// The button that takes control, with the person who has it now.
func takeLabel(_ s: StreamInfo) -> String { s.controller.isEmpty ? "Take control" : "Take over from \(s.controller)" }
