#if DEBUG
import Foundation

/// Screens with sample boxes, for a look at the app without a box: start it with `-sample SCREEN`.
@MainActor
enum Samples {
    private final class Sample: EngineApi, @unchecked Sendable {
        private let lock = NSLock()
        private var control = false

        func call(_ name: String, _ a: [String: Any]) -> String {
            switch name {
            case "boxes": UserDefaults.standard.string(forKey: "sample") == "empty" ? "[]" : #"[{"name":"Rack server","address":"192.0.2.5:443","signedIn":true,"tunnel":true,"status":"online"},{"name":"Workshop PC","address":"192.0.2.6:443","signedIn":true,"tunnel":false,"status":"offline"},{"name":"Media player","address":"192.0.2.7:443","signedIn":false,"tunnel":false,"status":"online"}]"#
            case "nearby": UserDefaults.standard.string(forKey: "sample") == "empty" ? "[]" : #"[{"name":"tapkvm-lab","address":"192.0.2.9:443"}]"#
            case "stream": #"{"state":"Connected","route":"Local network","control":\#(lock.withLock { control }),"keyboard":true,"width":1280,"height":720,"details":"1280 x 720, 30 fps","macros":["Open menu"],"mayMouse":true,"quality":{"may":true,"auto":true,"level":0,"levels":["Best","Small"]}}"#
            case "control":
                lock.withLock {
                    control = a["take"] as? Bool ?? false
                    return ""
                }
            case "specialKeys": #"["Ctrl+Alt+Del","Alt+Tab","Alt+F4","Win+L"]"#
            case "details": #"[["Server","Rack server"],["Address","192.0.2.5:443"],["Certificate","\#(String(repeating: "ab", count: 32))"]]"#
            case "deviceName": "iPhone (1a2b)"
            default: ""
            }
        }
    }

    static func model() -> AppModel? {
        guard let what = UserDefaults.standard.string(forKey: "sample") else { return nil }
        let prefs = DevicePrefs()
        prefs.put("permissions-seen", what == "first" ? "" : "yes")
        let m = AppModel(engine: Sample(), prefs: prefs)
        Task {
            await m.poll()
            switch what {
            case "settings": m.show(.settings)
            case "signin": m.open(m.boxes[2])
            case "viewer", "more", "full", "control":
                m.open(m.boxes[0])
                if what == "control" { m.toggleControl() }
                await m.poll()
                let (w, h) = (1280, 720)
                var d = Data(count: w * h * 4)
                for y in 0..<h { for x in 0..<w { for (c, v) in [40 + x / 12, 70 + y / 8, 130, 255].enumerated() { d[(y * w + x) * 4 + c] = UInt8(v) } } }
                Pictures.shared.show(d, w, h)
                if what == "more" { m.open(.more) }
                if what == "full" { m.toggleFullScreen() }
            default: break
            }
        }
        return m
    }
}
#endif
