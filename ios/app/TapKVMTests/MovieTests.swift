import AVFoundation
import Foundation
import Testing
@testable import TapKVM

private final class Here {}

struct MovieTests {
    /// 24 s of picture from the writer of the engine. Its sound is a tone from 12 to 16 s, and silence.
    private func recording() throws -> URL {
        try #require(Bundle(for: Here.self).url(forResource: "late", withExtension: "mkv"))
    }

    @Test func thePartsOfARecording() throws {
        let d = try Data(contentsOf: recording())
        let p = try Movie.parts(d)
        #expect(p.blocks.filter(\.video).count == 720)
        #expect(p.blocks.first(where: \.video)?.key == true)
        #expect(p.avcc.first == 1 && p.width > 0 && p.height > 0)
        // Cut off by the end of the app, and not a recording at all.
        let cut = try Movie.parts(d.prefix(d.count / 2))
        #expect(cut.blocks.filter(\.video).count > 100)
        #expect(throws: Movie.Fault.self) { try Movie.parts(Data("no recording".utf8)) }
        #expect(throws: Movie.Fault.self) { try Movie.parts(Data()) }
    }

    @Test func iosPlaysTheMovieFromItsStart() async throws {
        let to = URL.temporaryDirectory.appending(path: "movie-\(UUID().uuidString).mp4")
        defer { try? FileManager.default.removeItem(at: to) }
        try await Movie.convert(recording(), to: to)
        let asset = AVURLAsset(url: to)
        #expect(try await asset.load(.isPlayable))
        let length = try await asset.load(.duration).seconds
        #expect(abs(length - 24) < 0.3, "the length is \(length)")
        for type in [AVMediaType.video, .audio] {
            let track = try #require(try await asset.loadTracks(withMediaType: type).first)
            let range = try await track.load(.timeRange)
            #expect(range.start.seconds < 0.05, "the \(type.rawValue) track starts at \(range.start.seconds)")
        }
        // The first picture decodes.
        let picture = try await AVAssetImageGenerator(asset: asset).image(at: .zero).image
        #expect(picture.width > 0)
        // The tone keeps its time.
        let track = try #require(try await asset.loadTracks(withMediaType: .audio).first)
        let reader = try AVAssetReader(asset: asset)
        let out = AVAssetReaderTrackOutput(track: track, outputSettings: [AVFormatIDKey: kAudioFormatLinearPCM, AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false, AVLinearPCMIsNonInterleaved: false, AVLinearPCMIsBigEndianKey: false])
        reader.add(out)
        reader.startReading()
        var loud: [Double] = []
        while let s = out.copyNextSampleBuffer() {
            guard let b = s.dataBuffer else { continue }
            var bytes = [Int16](repeating: 0, count: b.dataLength / 2)
            CMBlockBufferCopyDataBytes(b, atOffset: 0, dataLength: b.dataLength, destination: &bytes)
            if (bytes.map { abs(Int($0)) }.max() ?? 0) > 1000 { loud.append(s.presentationTimeStamp.seconds) }
        }
        let first = try #require(loud.first), last = try #require(loud.last)
        #expect(abs(first - 12) < 0.3 && abs(last - 16) < 0.3, "the tone goes from \(first) to \(last)")
    }
}
