import Foundation
import Network

/// Looks for boxes with Bonjour, a service of iOS. An app that listens itself needs a permission from Apple.
@MainActor
final class Search {
    private var browser: NWBrowser?
    /// The address of each box, by the name of its service.
    private var places: [NWEndpoint: String] = [:]
    private var asked: [NWEndpoint: NWConnection] = [:]
    private var boxes: [NWEndpoint: (name: String, fingerprint: String)] = [:]
    /// The boxes with their address, in the JSON of the call `found`.
    var found: (String) -> Void = { _ in }
    /// iOS refuses the local network, or allows it again.
    var refused: (Bool) -> Void = { _ in }

    func start() {
        if browser != nil { return }
        let b = NWBrowser(for: .bonjourWithTXTRecord(type: "_tapkvm._tcp", domain: nil), using: .tcp)
        b.stateUpdateHandler = { [weak self] s in MainActor.assumeIsolated { self?.state(s) } }
        b.browseResultsChangedHandler = { [weak self] r, _ in MainActor.assumeIsolated { self?.results(r) } }
        b.start(queue: .main)
        browser = b
    }

    func stop() {
        browser?.cancel()
        browser = nil
        asked.values.forEach { $0.cancel() }
        asked = [:]
    }

    /// Look again now (pull to refresh).
    func again() {
        stop()
        places = [:]
        start()
    }

    private func state(_ s: NWBrowser.State) {
        switch s {
        case .waiting(.dns(let e)): refused(e == DNSServiceErrorType(kDNSServiceErr_PolicyDenied))
        case .ready: refused(false)
        case .failed: stop()
        default: break
        }
    }

    private func results(_ all: Set<NWBrowser.Result>) {
        refused(false)
        boxes = [:]
        for r in all {
            guard case .service(let service, _, _, _) = r.endpoint else { continue }
            var (name, fp) = (service, "")
            if case .bonjour(let t) = r.metadata { (name, fp) = (t["name"] ?? service, t["fp"] ?? "") }
            boxes[r.endpoint] = (name, fp)
            if places[r.endpoint] == nil, asked[r.endpoint] == nil { resolve(r.endpoint, only4: true) }
        }
        tell()
    }

    /// Bonjour gives a name. A connection to it gives the address, and ends at once.
    private func resolve(_ e: NWEndpoint, only4: Bool) {
        let p = NWParameters.tcp
        if only4, let ip = p.defaultProtocolStack.internetProtocol as? NWProtocolIP.Options { ip.version = .v4 }
        let c = NWConnection(to: e, using: p)
        c.stateUpdateHandler = { [weak self, weak c] s in
            MainActor.assumeIsolated {
                guard let self, let c, self.asked[e] === c else { return }
                switch s {
                case .ready:
                    self.places[e] = c.currentPath?.remoteEndpoint.flatMap(address)
                    self.tell()
                case .failed, .waiting: break
                default: return
                }
                self.asked[e] = nil
                c.cancel()
                if self.places[e] == nil, only4 { self.resolve(e, only4: false) }
            }
        }
        asked[e] = c
        c.start(queue: .main)
    }

    private func tell() {
        let list = boxes.compactMap { e, b in places[e].map { ["name": b.name, "address": $0, "fingerprint": b.fingerprint] } }.sorted { $0["name"]! < $1["name"]! }
        if let d = try? JSONSerialization.data(withJSONObject: list) { found(String(decoding: d, as: UTF8.self)) }
    }
}

/// `192.0.2.5:443` or `[2001:db8::5]:443`, without the name of the network device.
func address(_ e: NWEndpoint) -> String? {
    guard case .hostPort(let host, let port) = e else { return nil }
    let bare = "\(host)".split(separator: "%").first.map(String.init) ?? ""
    if case .ipv6 = host { return "[\(bare)]:\(port)" }
    return "\(bare):\(port)"
}
