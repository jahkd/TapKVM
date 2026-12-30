import Foundation
@testable import TapKVM

let nothingRecorded = #"{"files":[],"sound":null,"error":null}"#
let two = #"[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":false,"status":"online"},{"name":"den","address":"192.0.2.6:443","signedIn":true,"tunnel":true,"status":"online"}]"#

/// The engine as the screens see it, with what each call did written down.
final class FakeEngine: EngineApi, @unchecked Sendable {
    private let lock = NSLock()
    private var log: [String] = []
    private var answers: [String: String] = [
        "boxes": "[]", "nearby": "[]", "deviceName": "iPhone (1a2b)", "specialKeys": #"["Ctrl+Alt+Del","Alt+Tab"]"#,
        "contact": #"{"name":"rack","fingerprint":"abab","reported":"AB:AB"}"#,
        "stream": #"{"state":"Connected","route":"local","control":false,"keyboard":true,"width":1280,"height":720}"#,
        "adminPage": #"{"remote":false,"tunnel":true,"canOpen":true,"canChange":true}"#,
        "stopRecording": nothingRecorded, "diagnostics": "TapKVM test",
    ]
    private var pairing = 0

    /// The calls so far: the name, then the arguments in the order of their names.
    var calls: [String] { lock.withLock { log } }

    func calls(_ name: String) -> [String] { calls.filter { $0 == name || $0.hasPrefix(name + " ") } }

    func answer(_ name: String, _ json: String) { lock.withLock { answers[name] = json } }

    func forget() { lock.withLock { log = [] } }

    func call(_ name: String, _ arguments: [String: Any]) -> String {
        lock.withLock {
            let quiet = ["boxes", "nearby", "stream", "specialKeys", "deviceName", "pairLink"].contains(name)
            if !quiet { log.append(([name] + arguments.sorted { $0.key < $1.key }.map { "\($0.key)=\($0.value)" }).joined(separator: " ")) }
            switch name {
            case "newPairing":
                pairing += 1
                return "\(pairing)"
            case "pairLink":
                return (arguments["text"] as? String ?? "").hasPrefix("tapkvm://")
                    ? #"{"host":"192.0.2.5:443","code":"123456","fingerprint":"cdcd"}"# : #"{"error":"Not a pairing code."}"#
            case "pair":
                if let a = answers["pair"] { return a }
                return arguments["number"] as? Int == pairing ? #"{"name":"rack"}"# : #"{"stopped":"rack"}"#
            case "stopRecording":
                defer { answers[name] = nothingRecorded }
                return answers[name] ?? ""
            default: return answers[name] ?? ""
            }
        }
    }
}

final class FakePrefs: Prefs {
    var kept: [String: String] = [:]
    func get(_ key: String) -> String { kept[key] ?? "" }
    func put(_ key: String, _ value: String) { kept[key] = value }
}

/// The model on a stand-in engine, with two saved boxes.
@MainActor
final class Bench {
    let e = FakeEngine()
    let prefs = FakePrefs()
    let m: AppModel
    var speaker: [String] = []
    var free = true
    var videos: [String] = []
    var pictures: [String] = []
    var why: String?

    init() {
        m = AppModel(engine: e, prefs: prefs)
        m.system.takeSpeaker = { [unowned self] in
            speaker.append("take")
            return free
        }
        m.system.leaveSpeaker = { [unowned self] in speaker.append("leave") }
        m.system.keepVideo = { [unowned self] f in
            videos.append(f)
            return why
        }
        m.system.keepPicture = { [unowned self] n in
            pictures.append(n)
            return why
        }
        e.answer("boxes", two)
    }

    /// Watch the first box.
    func watching() async {
        await m.poll()
        m.open(m.boxes[0])
        await m.poll()
    }

    func stream(_ more: String) async {
        e.answer("stream", #"{"state":"Connected","width":1280,"height":720,"# + more + "}")
        await m.poll()
    }

    func inControl(_ more: String = "") async { await stream(#""control":true"# + (more.isEmpty ? "" : "," + more)) }
}
