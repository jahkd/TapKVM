import AVFoundation
import Foundation
import SwiftUI
import Testing
@testable import TapKVM

struct GlueTests {
    /// The engine has its own threads. A function that belongs to the main thread ends the app there.
    @Test func theEngineCallsTheAppFromItsOwnThread() async {
        let answers = await withCheckedContinuation { (c: CheckedContinuation<[Int], Never>) in
            Thread.detachNewThread {
                let app = engineCalls
                var out = [UInt8](repeating: 0, count: 64)
                app.log("from another thread")
                app.picture(nil, 4, 2)   // another test looks at the picture
                let sealed = app.seal(false, [1, 2, 3], 3, &out, 64)
                let opus = app.opus_new()
                let sound = app.opus_decode(opus, [0xFF], 1, nil, 0)
                app.opus_free(opus)
                let video = app.video_open()
                let picture = app.video_decode(video, [0, 0, 1, 0x65, 1], 5)
                app.video_close(video)
                app.sound_close()
                c.resume(returning: [sealed, Int(sound), Int(picture)])
            }
        }
        #expect(answers == [31, -1, -1])
    }

    @Test func whatIsSealedOpensOnThisDeviceOnly() throws {
        let token = Data("a token".utf8)
        let sealed = try #require(Seal.seal(token))
        #expect(sealed.count == token.count + 28, "the engine gives room for this")
        #expect(sealed.range(of: token) == nil)
        #expect(Seal.open(sealed) == token)
        var other = sealed
        other[other.count - 1] ^= 1
        #expect(Seal.open(other) == nil)
    }

    @Test func theLengthOfAnOpusPacket() {
        // 20 ms full band, the same twice in one packet, 60 ms, 6 parts of 20 ms, too long, damaged.
        let packets: [([UInt8], Int)] = [([0xFC], 960), ([0xFD], 1920), ([0x18], 2880), ([0xFF, 6], 5760), ([0xFF, 7], 0), ([0xFF], 0), ([], 0)]
        for (p, frames) in packets { #expect(p.withUnsafeBufferPointer(opusFrames) == frames) }
    }

    @Test func iosDecodesTheSoundThatItMadeItself() throws {
        // A tone of 1 kHz, to Opus and back.
        let pcm = try #require(AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 48_000, channels: 2, interleaved: true))
        var d = AudioStreamBasicDescription(mSampleRate: 48_000, mFormatID: kAudioFormatOpus, mFormatFlags: 0, mBytesPerPacket: 0, mFramesPerPacket: 960,
                                            mBytesPerFrame: 0, mChannelsPerFrame: 2, mBitsPerChannel: 0, mReserved: 0)
        let opus = try #require(AVAudioFormat(streamDescription: &d))
        let encoder = try #require(AVAudioConverter(from: pcm, to: opus))
        let decoder = try #require(OpusDecoder())
        var heard: [Float] = []
        for k in 0..<25 {
            let from = try #require(AVAudioPCMBuffer(pcmFormat: pcm, frameCapacity: 960))
            from.frameLength = 960
            let samples = try #require(from.floatChannelData?[0])
            for i in 0..<960 {
                let s = Float(0.5 * sin(2 * Double.pi * 1000 * Double(k * 960 + i) / 48_000))
                samples[i * 2] = s
                samples[i * 2 + 1] = s
            }
            let packet = AVAudioCompressedBuffer(format: opus, packetCapacity: 1, maximumPacketSize: max(encoder.maximumOutputPacketSize, 1500))
            nonisolated(unsafe) var given = false
            nonisolated(unsafe) let input = from
            encoder.convert(to: packet, error: nil) { _, state in
                state.pointee = given ? .noDataNow : .haveData
                defer { given = true }
                return given ? nil : input
            }
            if packet.byteLength == 0 { continue }
            var out = [Float](repeating: 0, count: 5760 * 2)
            let n = decoder.decode(packet.data.assumingMemoryBound(to: UInt8.self), Int(packet.byteLength), &out, out.count)
            #expect(n >= 0)
            heard += out.prefix(max(n, 0))
        }
        #expect(heard.count > 30_000)
        let loud = heard.suffix(20_000).map(abs).max() ?? 0
        #expect(loud > 0.4 && loud < 0.65, "the loudest sample is \(loud)")
    }

    @Test @MainActor func aPictureReachesTheLayer() async throws {
        let layer = CALayer()
        Pictures.shared.layer = layer
        Pictures.shared.show(Data(repeating: 255, count: 16), 2, 2)
        for _ in 0..<50 where layer.contents == nil { try await Task.sleep(for: .milliseconds(10)) }
        #expect(Pictures.shared.newest?.width == 2 && layer.contents != nil)
        Pictures.shared.clear()
        #expect(Pictures.shared.newest == nil && layer.contents == nil)
    }
}

/// D268: each text and icon stands out from what is behind it, in the dark and the light theme.
@MainActor
struct LookTests {
    /// The contrast of two colours, as WCAG counts it: 1 to 21.
    private func contrast(_ a: Color, _ b: Color, dark: Bool) -> Double {
        let with = UITraitCollection(userInterfaceStyle: dark ? .dark : .light)
        func light(_ c: Color) -> Double {
            var (r, g, b, a) = (CGFloat(0), CGFloat(0), CGFloat(0), CGFloat(0))
            UIColor(c).resolvedColor(with: with).getRed(&r, green: &g, blue: &b, alpha: &a)
            func line(_ v: CGFloat) -> Double { v <= 0.04045 ? Double(v) / 12.92 : pow((Double(v) + 0.055) / 1.055, 2.4) }
            return 0.2126 * line(r) + 0.7152 * line(g) + 0.0722 * line(b) + 0.05
        }
        let (x, y) = (light(a), light(b))
        return max(x, y) / min(x, y)
    }

    @Test(arguments: [true, false]) func theColoursStandOut(dark: Bool) {
        for (name, ink) in [("primary", Look.primary), ("quiet", Look.quiet), ("error", Look.error), ("success", Look.success), ("text", Color.primary)] {
            #expect(contrast(ink, Look.background, dark: dark) >= 4.5, "\(name) on the background")
            #expect(contrast(ink, Look.card, dark: dark) >= 4.5, "\(name) on a card")
        }
        #expect(contrast(Look.onPrimary, Look.primary, dark: dark) >= 4.5)
        #expect(contrast(Look.onTonal, Look.tonal, dark: dark) >= 4.5)
        #expect(contrast(Look.onPicture, .black, dark: dark) >= 4.5)
        #expect(contrast(Look.background, .primary, dark: dark) >= 4.5, "the message at the bottom")
    }
}
