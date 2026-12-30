import AVFoundation
import Foundation

/// A recording of the engine is a Matroska file (crates/tapkvm-proto/src/mkv.rs). iOS does not play
/// this type and Photos does not take it. This makes an MP4 file of it: the picture is copied as it
/// is, and the sound goes from Opus to AAC.
enum Movie {
    struct Fault: LocalizedError {
        let errorDescription: String?
        init(_ s: String) { errorDescription = s }
    }

    /// One picture or one packet of sound.
    struct Block: Equatable {
        var video: Bool
        var ms: Int
        var key: Bool
        var data: Range<Int>
    }

    struct Parts {
        var avcc = Data()
        var width = 0
        var height = 0
        var blocks: [Block] = []
    }

    /// Read the parts of a file. A file that was cut off is good up to its last complete part.
    static func parts(_ d: Data) throws -> Parts {
        var p = Parts()
        try walk(d, 0..<d.count) { id, body in
            switch id {
            case 0x18538067, 0x1654AE6B: return true
            case 0xAE:
                var track = Parts()
                var number = 0
                try walk(d, body) { id, r in
                    switch id {
                    case 0xD7: number = whole(d, r)
                    case 0x63A2: track.avcc = d.subdata(in: r)
                    case 0xE0: return true
                    case 0xB0: track.width = whole(d, r)
                    case 0xBA: track.height = whole(d, r)
                    default: break
                    }
                    return false
                }
                if number == 1 { p = track }
            case 0x1F43B675:
                var start = 0
                try walk(d, body) { id, r in
                    if id == 0xE7 { start = whole(d, r) }
                    if id == 0xA3, r.count > 4 {
                        let from = Int(Int16(bitPattern: UInt16(d[r.lowerBound + 1]) << 8 | UInt16(d[r.lowerBound + 2])))
                        p.blocks.append(Block(video: d[r.lowerBound] == 0x81, ms: max(start + from, 0), key: d[r.lowerBound + 3] & 0x80 != 0, data: r.lowerBound + 4..<r.upperBound))
                    }
                    return false
                }
            default: break
            }
            return false
        }
        if p.avcc.isEmpty || p.width == 0 || p.height == 0 || !p.blocks.contains(where: \.video) { throw Fault("The recording has no picture.") }
        return p
    }

    /// Give each element in `range` to `got`. When it says `true`, the elements inside follow.
    private static func walk(_ d: Data, _ range: Range<Int>, _ got: (Int, Range<Int>) throws -> Bool) throws {
        var at = range.lowerBound
        while at < range.upperBound {
            guard let (id, a) = number(d, at, range.upperBound, marked: true), let (size, b) = number(d, a, range.upperBound, marked: false) else { return }
            // A size of ones only is not known: the element goes on to the end.
            let end = size == (1 << (7 * (b - a))) - 1 ? range.upperBound : b + size
            if end > range.upperBound { return }
            at = try got(id, b..<end) ? b : end
        }
    }

    /// A number of variable length, and where it ends. `marked`: with the bit that gives the length.
    private static func number(_ d: Data, _ at: Int, _ end: Int, marked: Bool) -> (Int, Int)? {
        guard at < end, d[at] != 0 else { return nil }
        let n = d[at].leadingZeroBitCount + 1
        guard at + n <= end else { return nil }
        var v = marked ? Int(d[at]) : Int(d[at]) & (0xFF >> n)
        for i in 1..<n { v = v << 8 | Int(d[at + i]) }
        return (v, at + n)
    }

    private static func whole(_ d: Data, _ r: Range<Int>) -> Int { r.count > 7 ? 0 : r.reduce(0) { $0 << 8 | Int(d[$1]) } }

    /// Write `from` as an MP4 file at `to`.
    static func convert(_ from: URL, to: URL) async throws {
        let d = try Data(contentsOf: from, options: .mappedIfSafe)
        let p = try parts(d)
        try? FileManager.default.removeItem(at: to)
        let w = try AVAssetWriter(outputURL: to, fileType: .mp4)
        w.shouldOptimizeForNetworkUse = true
        var format: CMFormatDescription?
        CMVideoFormatDescriptionCreate(allocator: nil, codecType: kCMVideoCodecType_H264, width: Int32(p.width), height: Int32(p.height),
                                       extensions: [kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms: ["avcC": p.avcc]] as CFDictionary, formatDescriptionOut: &format)
        guard let format else { throw Fault("The picture of the recording has an unknown format.") }
        let video = AVAssetWriterInput(mediaType: .video, outputSettings: nil, sourceFormatHint: format)
        let pictures = p.blocks.filter(\.video)
        let sounds = p.blocks.filter { !$0.video }
        w.add(video)
        var audio: AVAssetWriterInput?
        if !sounds.isEmpty {
            let a = AVAssetWriterInput(mediaType: .audio, outputSettings: [AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: 48_000, AVNumberOfChannelsKey: 2, AVEncoderBitRateKey: 128_000])
            w.add(a)
            audio = a
        }
        guard w.startWriting() else { throw w.error ?? Fault("The recording cannot be written.") }
        w.startSession(atSourceTime: .zero)
        // Both tracks at once: the writer takes the picture and the sound of the same time together.
        let v = Out(writer: w, input: video), sound = audio.map { Out(writer: w, input: $0) }
        try await withThrowingTaskGroup(of: Void.self) { g in
            g.addTask {
                defer { v.input.markAsFinished() }
                for (i, b) in pictures.enumerated() {
                    let next = i + 1 < pictures.count ? pictures[i + 1].ms : b.ms + 33
                    try await give(try picture(d.subdata(in: b.data), format, b, max(next - b.ms, 1)), to: v)
                }
            }
            if let sound {
                g.addTask {
                    defer { sound.input.markAsFinished() }
                    guard let decoder = OpusDecoder() else { throw Fault("iOS has no Opus decoder.") }
                    var room = [Float](repeating: 0, count: 5760 * 2)
                    for b in sounds {
                        let packet = d.subdata(in: b.data)
                        let n = packet.withUnsafeBytes { p in p.baseAddress.map { decoder.decode($0.assumingMemoryBound(to: UInt8.self), p.count, &room, room.count) } ?? -1 }
                        // A damaged packet is a short silence, not the end of the recording.
                        if n > 0 { try await give(try samples(room[0..<n], b.ms), to: sound) }
                    }
                }
            }
            try await g.waitForAll()
        }
        await w.finishWriting()
        if w.status != .completed { throw w.error ?? Fault("The recording cannot be written.") }
    }

    /// One track of the file. Only its own task uses the input, and the writer is made for more than one thread.
    private struct Out: @unchecked Sendable {
        let writer: AVAssetWriter
        let input: AVAssetWriterInput
    }

    private static func give(_ s: CMSampleBuffer, to o: Out) async throws {
        while !o.input.isReadyForMoreMediaData {
            if o.writer.status != .writing { throw o.writer.error ?? Fault("The recording cannot be written.") }
            try await Task.sleep(for: .milliseconds(2))
        }
        if !o.input.append(s) { throw o.writer.error ?? Fault("The recording cannot be written.") }
    }

    private static func picture(_ data: Data, _ format: CMFormatDescription, _ b: Block, _ length: Int) throws -> CMSampleBuffer {
        var block: CMBlockBuffer?
        CMBlockBufferCreateWithMemoryBlock(allocator: nil, memoryBlock: nil, blockLength: data.count, blockAllocator: nil, customBlockSource: nil,
                                           offsetToData: 0, dataLength: data.count, flags: kCMBlockBufferAssureMemoryNowFlag, blockBufferOut: &block)
        guard let block else { throw Fault("There is not enough memory.") }
        _ = data.withUnsafeBytes { CMBlockBufferReplaceDataBytes(with: $0.baseAddress!, blockBuffer: block, offsetIntoDestination: 0, dataLength: data.count) }
        let at = CMTime(value: CMTimeValue(b.ms), timescale: 1000)
        var timing = CMSampleTimingInfo(duration: CMTime(value: CMTimeValue(length), timescale: 1000), presentationTimeStamp: at, decodeTimeStamp: at)
        var size = data.count
        var s: CMSampleBuffer?
        CMSampleBufferCreateReady(allocator: nil, dataBuffer: block, formatDescription: format, sampleCount: 1, sampleTimingEntryCount: 1, sampleTimingArray: &timing,
                                  sampleSizeEntryCount: 1, sampleSizeArray: &size, sampleBufferOut: &s)
        guard let s else { throw Fault("There is not enough memory.") }
        if !b.key, let list = CMSampleBufferGetSampleAttachmentsArray(s, createIfNecessary: true) as? [NSMutableDictionary] {
            list.first?[kCMSampleAttachmentKey_NotSync as String] = true
        }
        return s
    }

    private static let pcm = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 48_000, channels: 2, interleaved: true)!

    private static func samples(_ samples: ArraySlice<Float>, _ ms: Int) throws -> CMSampleBuffer {
        let frames = samples.count / 2
        guard let b = AVAudioPCMBuffer(pcmFormat: pcm, frameCapacity: AVAudioFrameCount(frames)), let to = b.floatChannelData?[0] else { throw Fault("There is not enough memory.") }
        b.frameLength = AVAudioFrameCount(frames)
        samples.withUnsafeBufferPointer { to.update(from: $0.baseAddress!, count: frames * 2) }
        var s: CMSampleBuffer?
        CMAudioSampleBufferCreateWithPacketDescriptions(allocator: nil, dataBuffer: nil, dataReady: false, makeDataReadyCallback: nil, refcon: nil, formatDescription: pcm.formatDescription,
                                                        sampleCount: frames, presentationTimeStamp: CMTime(value: CMTimeValue(ms * 48), timescale: 48_000), packetDescriptions: nil, sampleBufferOut: &s)
        guard let s, CMSampleBufferSetDataBufferFromAudioBufferList(s, blockBufferAllocator: nil, blockBufferMemoryAllocator: nil, flags: 0, bufferList: b.audioBufferList) == noErr
        else { throw Fault("There is not enough memory.") }
        return s
    }
}
