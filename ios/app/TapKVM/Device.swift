import AVFoundation
import Photos
import UIKit

extension System {
    /// What the model needs from iOS.
    static let device = System(
        takeSpeaker: {
            // The engine activates the session when it opens the device. A call refuses it.
            (try? AVAudioSession.sharedInstance().setActive(true)) != nil
        },
        leaveSpeaker: { try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation) },
        keepVideo: { await keepMovie(URL(filePath: $0)) },
        keepPicture: { name in
            guard let png = Pictures.shared.newest.map(UIImage.init)?.pngData() else { return "There is no picture." }
            let file = URL.temporaryDirectory.appending(path: name + ".png")
            defer { try? FileManager.default.removeItem(at: file) }
            do { try png.write(to: file) } catch { return error.localizedDescription }
            return await addToPhotos(.photo, file)
        })
}

/// Copy a recording to Photos as an MP4 file. The recording goes away only when Photos has it.
func keepMovie(_ from: URL) async -> String? {
    let to = URL.temporaryDirectory.appending(path: from.deletingPathExtension().lastPathComponent + ".mp4")
    defer { try? FileManager.default.removeItem(at: to) }
    do { try await Movie.convert(from, to: to) } catch { return error.localizedDescription }
    let why = await addToPhotos(.video, to)
    if why == nil { try? FileManager.default.removeItem(at: from) }
    return why
}

/// Tell the model when a call, another app or the headphones change who can play.
@MainActor
func followSpeaker(_ m: AppModel) {
    let c = NotificationCenter.default
    c.addObserver(forName: AVAudioSession.interruptionNotification, object: nil, queue: .main) { n in
        let type = (n.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt).flatMap(AVAudioSession.InterruptionType.init)
        let resume = AVAudioSession.InterruptionOptions(rawValue: n.userInfo?[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0).contains(.shouldResume)
        if let type { MainActor.assumeIsolated { m.focus(type == .began ? .paused : resume ? .gained : .lost) } }
    }
    c.addObserver(forName: AVAudioSession.routeChangeNotification, object: nil, queue: .main) { n in
        let gone = n.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt == AVAudioSession.RouteChangeReason.oldDeviceUnavailable.rawValue
        if gone { MainActor.assumeIsolated { m.focus(.unplugged) } }
    }
}

/// Add one file to Photos. TapKVM may only add: it cannot see the other photos. The answer is the reason why not, or nil.
func addToPhotos(_ type: PHAssetResourceType, _ file: URL) async -> String? {
    guard await PHPhotoLibrary.requestAuthorization(for: .addOnly) == .authorized else { return "Allow TapKVM to add to Photos in the iOS settings." }
    do {
        try await PHPhotoLibrary.shared().performChanges {
            let o = PHAssetResourceCreationOptions()
            o.originalFilename = file.lastPathComponent
            PHAssetCreationRequest.forAsset().addResource(with: type, fileURL: file, options: o)
        }
        return nil
    } catch { return error.localizedDescription }
}
