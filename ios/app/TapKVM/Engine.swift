import Foundation

/// The Rust engine (crates/tapkvm-mobile) by the names of its calls (calls.rs). The tests have a stand-in.
protocol EngineApi: AnyObject, Sendable {
    /// Calls that wait on the network block: make them with `AppModel.away`.
    func call(_ name: String, _ arguments: [String: Any]) -> String
}

extension EngineApi {
    @discardableResult
    func ask(_ name: String, _ arguments: [String: Any] = [:]) -> String { call(name, arguments) }
}

final class Engine: EngineApi {
    static let shared = Engine()

    private init() {}

    func call(_ name: String, _ arguments: [String: Any]) -> String {
        let json = (try? JSONSerialization.data(withJSONObject: arguments)).map { String(decoding: $0, as: UTF8.self) } ?? "{}"
        guard let p = tapkvm_call(name, json) else { return "" }
        defer { tapkvm_free(p) }
        return String(cString: p)
    }
}
