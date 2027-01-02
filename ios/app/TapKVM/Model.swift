import Foundation

/// How a saved box answers.
enum Status: String {
    case online, offline, other, unknown

    var label: String {
        switch self {
        case .online: "Online"
        case .offline: "Offline"
        case .other: "Its tunnel leads to another box"
        case .unknown: "Checking"
        }
    }
}

/// A saved box. Its address shows on the list. Its internet address never shows.
struct SavedBox: Equatable, Identifiable {
    var name: String
    var address: String
    var signedIn: Bool
    var tunnel: Bool
    var status: Status
    /// Its certificate: it stays the same when the address changes.
    var certificate = ""
    var id: String { address }
}

/// A box on this network that is not saved.
struct Found: Equatable, Identifiable {
    var name: String
    var address: String
    var id: String { address }
}

/// What a box shows at first contact.
struct Contact: Equatable {
    var name: String
    var fingerprint: String
    var reported: String

    /// The box reports another certificate than the one that answered: something is between them.
    var differs: Bool { !reported.isEmpty && normal(reported) != normal(fingerprint) }
}

struct PairLink: Equatable {
    var host: String
    var code: String
    var fingerprint: String
}

/// How a pairing ended. `stopped`: the person went away from it before the answer.
enum Paired: Equatable {
    case done(String)
    case stopped(String)
}

/// What a box says about its admin page (D185).
struct PageStatus: Equatable {
    var remote: Bool
    var tunnel: Bool
    var canOpen: Bool
    var canChange: Bool
}

/// The answer of the box when the app opens the admin page or changes the switch.
enum PageReply: Equatable {
    case link(String)
    case remote(Bool)
    /// The box wants the authenticator code, or the password. `why`: the last answer was wrong.
    case confirm(code: Bool, why: String?)
}

enum Postpone: String {
    case no, offer, asked
}

/// The countdown to a restart of the box, in words, and why.
struct Restart: Equatable {
    var text: String
    var reason: String
    var postpone: Postpone
}

/// The picture that the box sends to everyone (D125): the `level` of `levels`, chosen by the box when `auto`.
struct Quality: Equatable {
    var may: Bool
    var auto: Bool
    var level: Int
    var levels: [String]
}

/// The stream as the engine sees it.
struct StreamInfo: Equatable {
    var state = "Connecting…"
    var route = ""
    var control = false
    var keyboard = false
    var width = 0
    var height = 0
    var fps = 0.0
    var details = ""
    /// The video decoder in use, with the reason when the hardware failed.
    var decoder = ""
    var ended: String?
    /// Why control is not available, when the box says so.
    var note = ""
    var restart: Restart?
    /// A short message to show once.
    var say = ""
    /// The box can send sound.
    var sound = true
    /// The sound device is open for this stream.
    var playing = false
    /// The seconds of the recording, while one runs (D227).
    var recording: Int?
    /// Who holds control, "" for nobody.
    var controller = ""
    /// The box shows the source a mouse that moves by steps, as a plugged-in one.
    var relative = false
    /// This account may change the mouse type, while it is in control.
    var mayMouse = false
    var macros: [String] = []
    /// `nil`: the box says nothing about it (an older one).
    var quality: Quality?
}

/// The complete recordings, and how the last one ended.
struct Recorded: Equatable {
    var files: [String]
    var sound: Bool?
    var error: String
}

/// A failure that the engine reported, in words for people.
struct Failure: Error, Equatable {
    var text: String
}

/// Reads the JSON of the engine. A result with "error" becomes a failure with that text.
enum Read {
    typealias Object = [String: Any]

    private static func any(_ s: String) -> Any? {
        try? JSONSerialization.jsonObject(with: Data(s.utf8), options: .fragmentsAllowed)
    }

    private static func list(_ s: String) -> [Object] { any(s) as? [Object] ?? [] }

    private static func object(_ s: String) -> Result<Object, Failure> {
        guard let o = any(s) as? Object else { return .failure(Failure(text: "The app had a fault in this step. Try again.")) }
        if let e = o["error"] as? String { return .failure(Failure(text: e)) }
        return .success(o)
    }

    static func boxes(_ s: String) -> [SavedBox] {
        list(s).map {
            SavedBox(name: $0.text("name"), address: $0.text("address"), signedIn: $0.on("signedIn"), tunnel: $0.on("tunnel"),
                     status: Status(rawValue: $0.text("status")) ?? .unknown, certificate: $0.text("id"))
        }
    }

    static func found(_ s: String) -> [Found] {
        list(s).map { Found(name: $0.text("name"), address: $0.text("address")) }
    }

    static func contact(_ s: String) -> Result<Contact, Failure> {
        object(s).map { Contact(name: $0.text("name"), fingerprint: $0.text("fingerprint"), reported: $0.text("reported")) }
    }

    static func pairLink(_ s: String) -> Result<PairLink, Failure> {
        object(s).map { PairLink(host: $0.text("host"), code: $0.text("code"), fingerprint: $0.text("fingerprint")) }
    }

    static func paired(_ s: String) -> Result<Paired, Failure> {
        object(s).map { o in (o["stopped"] as? String).map(Paired.stopped) ?? .done(o.text("name")) }
    }

    static func pageStatus(_ s: String) -> Result<PageStatus, Failure> {
        object(s).map { PageStatus(remote: $0.on("remote"), tunnel: $0.on("tunnel"), canOpen: $0.on("canOpen"), canChange: $0.on("canChange")) }
    }

    static func page(_ s: String) -> Result<PageReply, Failure> {
        object(s).map { o in
            if let c = o["confirm"] as? String { return .confirm(code: c == "code", why: o["why"] as? String) }
            if let l = o["link"] as? String { return .link(l) }
            return .remote(o.on("remote"))
        }
    }

    static func stream(_ s: String) -> StreamInfo {
        guard let o = any(s) as? Object else { return StreamInfo() }
        var i = StreamInfo(state: o.text("state"), route: o.text("route"), control: o.on("control"), keyboard: o.on("keyboard"),
                           width: o.whole("width"), height: o.whole("height"), fps: o["fps"] as? Double ?? 0, details: o.text("details"), decoder: o.text("decoder"),
                           ended: o["ended"] as? String, note: o.text("note"), say: o.text("say"), sound: o["sound"] as? Bool ?? true,
                           playing: o.on("playing"), recording: o["recording"] as? Int, controller: o.text("controller"),
                           relative: o.text("mouse") == "relative", mayMouse: o.on("mayMouse"), macros: o["macros"] as? [String] ?? [])
        if let r = o["restart"] as? Object {
            i.restart = Restart(text: r.text("text"), reason: r.text("reason"), postpone: Postpone(rawValue: r.text("postpone")) ?? .no)
        }
        if let q = o["quality"] as? Object {
            i.quality = Quality(may: q.on("may"), auto: q.on("auto"), level: q.whole("level"), levels: q["levels"] as? [String] ?? [])
        }
        return i
    }

    static func recorded(_ s: String) -> Recorded {
        let o = any(s) as? Object ?? [:]
        return Recorded(files: o["files"] as? [String] ?? [], sound: o["sound"] as? Bool, error: o.text("error"))
    }

    static func details(_ s: String) -> [(name: String, value: String)] {
        (any(s) as? [[String]] ?? []).filter { $0.count == 2 }.map { ($0[0], $0[1]) }
    }

    static func strings(_ s: String) -> [String] { any(s) as? [String] ?? [] }
}

private extension [String: Any] {
    func text(_ key: String) -> String { self[key] as? String ?? "" }
    func on(_ key: String) -> Bool { self[key] as? Bool ?? false }
    func whole(_ key: String) -> Int { self[key] as? Int ?? 0 }
}

/// `0:07`, `12:34` or `1:02:03`.
func clock(_ seconds: Int) -> String {
    let two = { (n: Int) in n < 10 ? "0\(n)" : "\(n)" }
    let m = seconds / 60
    return m < 60 ? "\(m):\(two(seconds % 60))" : "\(m / 60):\(two(m % 60)):\(two(seconds % 60))"
}

/// A fingerprint without separators, in lower case.
func normal(_ fp: String) -> String { fp.filter { $0.isLetter || $0.isNumber }.lowercased() }

/// A fingerprint in pairs: `AB:CD:…`.
func pretty(_ fp: String) -> String {
    let s = Array(normal(fp).uppercased())
    return stride(from: 0, to: s.count, by: 2).map { String(s[$0..<min($0 + 2, s.count)]) }.joined(separator: ":")
}

/// The text over the picture: the statistics, or the state while no live picture shows.
func textOverPicture(_ s: StreamInfo, statistics: Bool) -> String? {
    if statistics { return s.details }
    // The panel in the middle says why it stopped.
    if s.ended != nil { return nil }
    return s.width == 0 || s.state != "Connected" ? s.state : nil
}

/// The name of a snapshot or a recording: the local date and time, as in the other apps.
func captureName(_ d: Date, _ zone: TimeZone = .current) -> String {
    let f = DateFormatter()
    f.locale = Locale(identifier: "en_US_POSIX")
    f.timeZone = zone
    f.dateFormat = "yyyy-MM-dd_HH-mm-ss-SSS"
    return "tapkvm-" + f.string(from: d)
}

/// `host` and `host:443` in any case are the same box.
func addressKey(_ address: String) -> String {
    let a = address.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    let host = a.split(separator: "]", omittingEmptySubsequences: false).last ?? ""
    return host.contains(":") ? a : a + ":443"
}
