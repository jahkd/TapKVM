import AVFoundation
import CryptoKit
import Foundation
import QuartzCore
import Security
import UIKit
import VideoToolbox
import os

/// What the engine needs from iOS (`TapkvmApp` in tapkvm.h). The engine calls these functions
/// from its own threads: nothing here belongs to the main thread.

private let logger = Logger(subsystem: "org.tapkvm.ios", category: "engine")

/// The system and the model (`iPhone14,5`), for the details of this viewer on the box (D259).
@MainActor
private func deviceWords() -> String {
    var info = utsname()
    uname(&info)
    let model = withUnsafeBytes(of: &info.machine) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
    return "\(UIDevice.current.systemName) \(UIDevice.current.systemVersion), \(model)"
}

/// Start the engine, once, before the first call.
@MainActor
func startEngine() {
    var folder = URL.applicationSupportDirectory.appending(path: "TapKVM", directoryHint: .isDirectory)
    try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    // The sign-ins are for this device only: a backup must not carry them to another one.
    var values = URLResourceValues()
    values.isExcludedFromBackup = true
    try? folder.setResourceValues(values)
    tapkvm_start(folder.path(percentEncoded: false), UIDevice.current.model, deviceWords(), engineCalls)
    Engine.shared.ask("videoHardware", ["limits": VideoHardware.limits])
}

/// What the engine calls, from its own threads. Not inside a function of the main thread: Swift
/// then ties these functions to that thread too, and ends the app at the first call.
nonisolated let engineCalls = TapkvmApp(
    seal: { open, data, len, out, room in
        guard let data, let out else { return -1 }
        let input = Data(bytes: data, count: len)
        guard let answer = open ? Seal.open(input) : Seal.seal(input), answer.count <= room else { return -1 }
        answer.copyBytes(to: out, count: answer.count)
        return answer.count
    },
    picture: { rgba, w, h in
        if let rgba { Pictures.shared.show(Data(bytes: rgba, count: w * h * 4), w, h) }
    },
    log: { line in
        if let line { logger.info("\(String(cString: line), privacy: .private)") }
    },
    sound_open: { SoundDevice.shared.open() },
    sound_close: { SoundDevice.shared.close() },
    opus_new: { OpusDecoder().map { Unmanaged.passRetained($0).toOpaque() } },
    opus_decode: { decoder, packet, len, out, room in
        guard let decoder, let packet, let out else { return -1 }
        return Unmanaged<OpusDecoder>.fromOpaque(decoder).takeUnretainedValue().decode(packet, len, out, room)
    },
    opus_free: { decoder in
        if let decoder { Unmanaged<OpusDecoder>.fromOpaque(decoder).release() }
    },
    video_open: { Unmanaged.passRetained(VideoHardware { Pictures.shared.show($0) }).toOpaque() },
    video_decode: { decoder, unit, len in
        guard let decoder, let unit else { return -1 }
        return Unmanaged<VideoHardware>.fromOpaque(decoder).takeUnretainedValue().decode(UnsafeBufferPointer(start: unit, count: len))
    },
    video_close: { decoder in
        if let decoder { Unmanaged<VideoHardware>.fromOpaque(decoder).release() }
    })

/// Seals the sign-ins with a key that never leaves the keychain of this device.
enum Seal {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var kept: SymmetricKey?

    private static func key() -> SymmetricKey? {
        lock.withLock {
            if let kept { return kept }
            let what: [CFString: Any] = [kSecClass: kSecClassGenericPassword, kSecAttrService: "org.tapkvm.ios", kSecAttrAccount: "boxes"]
            var found: CFTypeRef?
            let status = SecItemCopyMatching(what.merging([kSecReturnData: true]) { $1 } as CFDictionary, &found)
            if status == errSecSuccess, let d = found as? Data, d.count == 32 {
                kept = SymmetricKey(data: d)
                return kept
            }
            // Only when there is no key: another fault must not replace the key of the saved sign-ins.
            guard status == errSecItemNotFound else {
                logger.error("the keychain does not answer: \(status)")
                return nil
            }
            let new = SymmetricKey(size: .bits256)
            let data = new.withUnsafeBytes { Data($0) }
            let added = SecItemAdd(what.merging([kSecValueData: data, kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly]) { $1 } as CFDictionary, nil)
            guard added == errSecSuccess else {
                logger.error("the keychain keeps no key: \(added)")
                return nil
            }
            kept = new
            return new
        }
    }

    static func seal(_ plain: Data) -> Data? {
        key().flatMap { try? AES.GCM.seal(plain, using: $0).combined }
    }

    static func open(_ sealed: Data) -> Data? {
        key().flatMap { k in (try? AES.GCM.SealedBox(combined: sealed)).flatMap { try? AES.GCM.open($0, using: k) } }
    }
}

/// The newest picture of the stream, for the viewer and for a snapshot.
final class Pictures: @unchecked Sendable {
    static let shared = Pictures()
    private let lock = NSLock()
    /// From software, or from the video hardware.
    private enum Picture {
        case image(CGImage)
        case buffer(CVPixelBuffer)

        var contents: Any {
            switch self {
            case .image(let i): i
            case .buffer(let b): CVPixelBufferGetIOSurface(b)?.takeUnretainedValue() ?? b
            }
        }
    }

    private var picture: Picture?
    private var waiting = false
    @MainActor weak var layer: CALayer? { didSet { layer?.contents = lock.withLock { picture }?.contents } }

    init() {}

    /// The picture for a snapshot.
    var newest: CGImage? {
        switch lock.withLock({ picture }) {
        case nil: return nil
        case .image(let i): return i
        case .buffer(let b):
            var made: CGImage?
            VTCreateCGImageFromCVPixelBuffer(b, options: nil, imageOut: &made)
            return made
        }
    }

    /// From the engine's thread. A slow main thread gets the newest picture, not a queue of old ones.
    func show(_ rgba: Data, _ w: Int, _ h: Int) {
        guard let from = CGDataProvider(data: rgba as CFData), let made = CGImage(
            width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!,
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue), provider: from, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
        else { return }
        show(.image(made))
    }

    func show(_ b: CVPixelBuffer) { show(.buffer(b)) }

    private func show(_ new: Picture) {
        let first = lock.withLock {
            picture = new
            defer { waiting = true }
            return !waiting
        }
        if first { DispatchQueue.main.async { self.draw() } }
    }

    @MainActor private func draw() {
        let now = lock.withLock {
            waiting = false
            return picture
        }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer?.contents = now?.contents
        CATransaction.commit()
    }

    /// A new stream does not show the last picture of the one before.
    @MainActor func clear() {
        lock.withLock { picture = nil }
        layer?.contents = nil
    }
}

/// The speaker or the headphones, as iOS selects.
final class SoundDevice: @unchecked Sendable {
    static let shared = SoundDevice()
    private let lock = NSLock()
    private var engine: AVAudioEngine?
    private var watch: NSObjectProtocol?

    /// The answer is the rate in Hz, or 0.
    func open() -> UInt32 {
        lock.withLock {
            let session = AVAudioSession.sharedInstance()
            do {
                try session.setCategory(.playback, mode: .moviePlayback)
                try session.setActive(true)
                let rate = session.sampleRate
                guard let format = AVAudioFormat(standardFormatWithSampleRate: rate, channels: 2) else { return 0 }
                let e = AVAudioEngine()
                let node = AVAudioSourceNode(format: format, renderBlock: Self.render(MixRoom()))
                e.attach(node)
                e.connect(node, to: e.mainMixerNode, format: format)
                try e.start()
                engine = e
                // Other headphones, another rate: the engine opens the new device.
                watch = NotificationCenter.default.addObserver(forName: .AVAudioEngineConfigurationChange, object: e, queue: nil) { _ in tapkvm_sound_lost() }
                return UInt32(rate)
            } catch {
                logger.error("no sound device: \(error.localizedDescription)")
                return 0
            }
        }
    }

    func close() {
        lock.withLock {
            watch.map(NotificationCenter.default.removeObserver)
            watch = nil
            engine?.stop()
            engine = nil
        }
    }

    /// Room for the sound before it is parted into left and right: the sound thread allocates nothing.
    private final class MixRoom: @unchecked Sendable {
        static let frames = 1024
        let both = UnsafeMutablePointer<Float>.allocate(capacity: MixRoom.frames * 2)
        deinit { both.deallocate() }
    }

    private static func render(_ room: MixRoom) -> AVAudioSourceNodeRenderBlock {
        { _, _, count, list in
            let out = UnsafeMutableAudioBufferListPointer(list)
            var done = 0
            while done < Int(count) {
                let n = min(Int(count) - done, MixRoom.frames)
                room.both.update(repeating: 0, count: n * 2)
                tapkvm_sound(room.both, n)
                for (c, b) in out.enumerated() {
                    guard let to = b.mData?.assumingMemoryBound(to: Float.self) else { continue }
                    for i in 0..<n { to[done + i] = room.both[i * 2 + min(c, 1)] }
                }
                done += n
            }
            return noErr
        }
    }
}

/// The frames (at 48 kHz) in an Opus packet (RFC 6716, 3.1), or 0 when it is damaged.
func opusFrames(_ packet: UnsafeBufferPointer<UInt8>) -> Int {
    guard let toc = packet.first else { return 0 }
    let config = Int(toc >> 3)
    let one = config < 12 ? [480, 960, 1920, 2880][config & 3] : config < 16 ? [480, 960][config & 1] : [120, 240, 480, 960][config & 3]
    let n = switch toc & 3 {
    case 0: 1
    case 1, 2: 2
    default: packet.count > 1 ? Int(packet[1] & 63) : 0
    }
    return one * n <= 5760 ? one * n : 0
}

/// Opus to samples (48 kHz, two channels) by iOS itself.
final class OpusDecoder: @unchecked Sendable {
    private let pcm = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 48_000, channels: 2, interleaved: true)!
    private var opus: AVAudioFormat?
    private var converter: AVAudioConverter?
    private var frames = 0

    init?() { if !prepare(960) { return nil } }

    /// The converter is for packets of one length. The box does not change it in a stream.
    private func prepare(_ n: Int) -> Bool {
        if n == frames { return true }
        var d = AudioStreamBasicDescription(mSampleRate: 48_000, mFormatID: kAudioFormatOpus, mFormatFlags: 0, mBytesPerPacket: 0,
                                            mFramesPerPacket: UInt32(n), mBytesPerFrame: 0, mChannelsPerFrame: 2, mBitsPerChannel: 0, mReserved: 0)
        guard let f = AVAudioFormat(streamDescription: &d), let c = AVAudioConverter(from: f, to: pcm) else { return false }
        (opus, converter, frames) = (f, c, n)
        return true
    }

    /// How many samples came, or -1.
    func decode(_ packet: UnsafePointer<UInt8>, _ len: Int, _ out: UnsafeMutablePointer<Float>, _ room: Int) -> Int {
        let n = opusFrames(UnsafeBufferPointer(start: packet, count: len))
        guard n > 0, n * 2 <= room, prepare(n), let opus, let converter,
              let to = AVAudioPCMBuffer(pcmFormat: pcm, frameCapacity: AVAudioFrameCount(n)) else { return -1 }
        let from = AVAudioCompressedBuffer(format: opus, packetCapacity: 1, maximumPacketSize: len)
        from.data.copyMemory(from: packet, byteCount: len)
        from.byteLength = UInt32(len)
        from.packetCount = 1
        from.packetDescriptions?.pointee = AudioStreamPacketDescription(mStartOffset: 0, mVariableFramesInPacket: 0, mDataByteSize: UInt32(len))
        nonisolated(unsafe) var given = false
        nonisolated(unsafe) let input = from
        var fault: NSError?
        let status = converter.convert(to: to, error: &fault) { _, state in
            state.pointee = given ? .noDataNow : .haveData
            defer { given = true }
            return given ? nil : input
        }
        guard status != .error, let data = to.floatChannelData?[0] else { return -1 }
        // The first packet gives fewer frames: the decoder starts with its delay.
        let samples = Int(to.frameLength) * 2
        out.update(from: data, count: samples)
        return samples
    }
}
