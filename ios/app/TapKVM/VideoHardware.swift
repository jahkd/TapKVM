import CoreMedia
import Foundation
import VideoToolbox

/// The video hardware of the device. The engine gives it one picture at a time, and goes on in
/// software when it fails (D215).
final class VideoHardware: @unchecked Sendable {
    /// What the engine tells the box, in the words of `Caps` (crates/tapkvm-mobile/src/decoder.rs).
    /// Each device with iOS 18 decodes this size.
    static let limits = #"{"name":"VideoToolbox","lowLatency":true,"minWidth":16,"minHeight":16,"maxWidth":4096,"maxHeight":2304,"modes":[{"width":3840,"height":2160,"fps":30}]}"#

    private var session: VTDecompressionSession?
    private var format: CMVideoFormatDescription?
    private var sets: [Data] = []
    private let show: @Sendable (CVPixelBuffer) -> Void

    init(show: @escaping @Sendable (CVPixelBuffer) -> Void) { self.show = show }

    deinit { if let session { VTDecompressionSessionInvalidate(session) } }

    /// The units of a picture, without their start codes.
    static func units(_ d: UnsafeBufferPointer<UInt8>) -> [Range<Int>] {
        var out: [Range<Int>] = []
        var (i, start) = (0, -1)
        while i + 2 < d.count {
            if d[i] == 0, d[i + 1] == 0, d[i + 2] == 1 {
                if start >= 0 {
                    var end = i
                    while end > start, d[end - 1] == 0 { end -= 1 }
                    if end > start { out.append(start..<end) }
                }
                start = i + 3
                i = start
            } else { i += 1 }
        }
        if start >= 0, start < d.count { out.append(start..<d.count) }
        return out
    }

    /// 1: a picture shows. 0: none came yet. -1: it does not work.
    func decode(_ d: UnsafeBufferPointer<UInt8>) -> Int32 {
        var (sps, pps, slices): ([Data], [Data], Data) = ([], [], Data())
        for r in Self.units(d) {
            let unit = UnsafeBufferPointer(rebasing: d[r])
            switch unit[0] & 31 {
            case 1...5:
                withUnsafeBytes(of: UInt32(unit.count).bigEndian) { slices.append(contentsOf: $0) }
                slices.append(unit)
            case 7: sps.append(Data(buffer: unit))
            case 8: pps.append(Data(buffer: unit))
            default: break
            }
        }
        if !sps.isEmpty, !pps.isEmpty, sps + pps != sets, !prepare(sps + pps) { return -1 }
        if slices.isEmpty { return 0 }
        guard let session, let sample = sample(slices) else { return -1 }
        nonisolated(unsafe) var answer: Int32 = 0
        // Without flags, the picture comes before the call ends.
        let status = VTDecompressionSessionDecodeFrame(session, sampleBuffer: sample, flags: [], infoFlagsOut: nil) { [show] status, _, picture, _, _ in
            if status != noErr { answer = -1 } else if let picture {
                show(picture)
                answer = 1
            }
        }
        return status == noErr ? answer : -1
    }

    private func prepare(_ new: [Data]) -> Bool {
        if let session { VTDecompressionSessionInvalidate(session) }
        session = nil
        guard let f = try? CMVideoFormatDescription(h264ParameterSets: new, nalUnitHeaderLength: 4) else { return false }
        // Pictures that the layer of the viewer shows as they are.
        let pixels: [CFString: Any] = [kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_32BGRA, kCVPixelBufferIOSurfacePropertiesKey: [CFString: Any]()]
        guard VTDecompressionSessionCreate(allocator: nil, formatDescription: f, decoderSpecification: nil, imageBufferAttributes: pixels as CFDictionary,
                                           decompressionSessionOut: &session) == noErr, let session else { return false }
        VTSessionSetProperty(session, key: kVTDecompressionPropertyKey_RealTime, value: kCFBooleanTrue)
        (format, sets) = (f, new)
        return true
    }

    private func sample(_ slices: Data) -> CMSampleBuffer? {
        guard let format else { return nil }
        var block: CMBlockBuffer?
        CMBlockBufferCreateWithMemoryBlock(allocator: nil, memoryBlock: nil, blockLength: slices.count, blockAllocator: nil, customBlockSource: nil,
                                           offsetToData: 0, dataLength: slices.count, flags: kCMBlockBufferAssureMemoryNowFlag, blockBufferOut: &block)
        guard let block else { return nil }
        _ = slices.withUnsafeBytes { CMBlockBufferReplaceDataBytes(with: $0.baseAddress!, blockBuffer: block, offsetIntoDestination: 0, dataLength: slices.count) }
        var size = slices.count
        var s: CMSampleBuffer?
        CMSampleBufferCreateReady(allocator: nil, dataBuffer: block, formatDescription: format, sampleCount: 1, sampleTimingEntryCount: 0, sampleTimingArray: nil,
                                  sampleSizeEntryCount: 1, sampleSizeArray: &size, sampleBufferOut: &s)
        return s
    }
}
