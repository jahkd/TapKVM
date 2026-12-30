import CoreVideo
import Foundation
import Network
import Testing
@testable import TapKVM

private final class Here {}

private final class Seen: @unchecked Sendable {
    var sizes: [Int] = []
}

struct DeviceTests {
    @Test func theAddressOfAFoundBox() {
        #expect(address(.hostPort(host: "192.0.2.5", port: 443)) == "192.0.2.5:443")
        #expect(address(.hostPort(host: .ipv4(IPv4Address("192.0.2.5%lo0") ?? .any), port: 8443))?.contains("%") == false)
        #expect(address(.hostPort(host: "2001:db8::5", port: 443)) == "[2001:db8::5]:443")
        #expect(address(.service(name: "rack", type: "_tapkvm._tcp", domain: "local", interface: nil)) == nil)
    }

    @Test func theUnitsOfAPicture() {
        let d: [UInt8] = [0, 0, 0, 1, 9, 16, 0, 0, 1, 0x67, 5, 0, 0, 0, 1, 0x65, 7]
        #expect(d.withUnsafeBufferPointer(VideoHardware.units) == [4..<6, 9..<11, 15..<17])
        #expect([UInt8]().withUnsafeBufferPointer(VideoHardware.units).isEmpty)
    }

    /// The pictures of the recording, as the box sends them.
    @Test func theVideoHardwareDecodesTheStream() throws {
        let file = try #require(Bundle(for: Here.self).url(forResource: "late", withExtension: "mkv"))
        let d = try Data(contentsOf: file)
        let p = try Movie.parts(d)
        let seen = Seen()
        let v = VideoHardware { seen.sizes.append(CVPixelBufferGetWidth($0)) }
        let code: [UInt8] = [0, 0, 0, 1]
        let (spsLength, start) = (Int(p.avcc[6]) << 8 | Int(p.avcc[7]), 8)
        let sps = p.avcc.subdata(in: start..<start + spsLength), pps = p.avcc.subdata(in: start + spsLength + 3..<p.avcc.count)
        for (i, b) in p.blocks.filter(\.video).prefix(30).enumerated() {
            var au = i == 0 ? Data(code) + sps + Data(code) + pps : Data()
            var at = b.data.lowerBound
            while at + 4 < b.data.upperBound {
                let n = d[at..<at + 4].reduce(0) { $0 << 8 | Int($1) }
                au += Data(code) + d.subdata(in: at + 4..<at + 4 + n)
                at += 4 + n
            }
            let answer = au.withUnsafeBytes { v.decode($0.bindMemory(to: UInt8.self)) }
            #expect(answer >= 0, "picture \(i)")
        }
        #expect(seen.sizes.count >= 28 && seen.sizes.allSatisfy { $0 == p.width })
        let bad: [UInt8] = [0, 0, 1, 0x65, 1, 2, 3]
        #expect(bad.withUnsafeBufferPointer(VideoHardware { _ in }.decode) == -1, "a picture before its parameter sets")
    }

    @Test @MainActor func aRefusedNetworkShows() {
        let b = Bench()
        b.m.localNetwork(refused: true)
        #expect(b.m.networkOff)
        b.m.localNetwork(refused: false)
        #expect(!b.m.networkOff)
    }
}
