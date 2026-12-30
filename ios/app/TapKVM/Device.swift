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
        keepVideo: { _ in "This version cannot copy it." },
        keepPicture: { name in
            guard let png = Pictures.shared.newest.map(UIImage.init)?.pngData() else { return "There is no picture." }
            return await addToPhotos(.photo, png, name + ".png")
        })
}

/// Add one file to Photos. TapKVM may only add: it cannot see the other photos. The answer is the reason why not, or nil.
func addToPhotos(_ type: PHAssetResourceType, _ data: Data, _ name: String) async -> String? {
    guard await PHPhotoLibrary.requestAuthorization(for: .addOnly) == .authorized else { return "Allow TapKVM to add to Photos in the iOS settings." }
    do {
        try await PHPhotoLibrary.shared().performChanges {
            let o = PHAssetResourceCreationOptions()
            o.originalFilename = name
            PHAssetCreationRequest.forAsset().addResource(with: type, data: data, options: o)
        }
        return nil
    } catch { return error.localizedDescription }
}
