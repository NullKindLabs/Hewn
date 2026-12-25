import AVFoundation
import Foundation

/// Plays a quiet, short, synthesized UI cue when microphone capture is ready.
/// Uses an in-memory PCM WAV buffer via `AVAudioPlayer` with no external assets,
/// files, network access, or microphone usage.
@MainActor
final class RecordingCue {
    private static let playerVolume: Float = 0.85

    private let player: AVAudioPlayer?

    init() {
        let data = RecordingCueWave.makeData()
        let audioPlayer = try? AVAudioPlayer(data: data, fileTypeHint: AVFileType.wav.rawValue)
        audioPlayer?.numberOfLoops = 0
        audioPlayer?.volume = Self.playerVolume
        audioPlayer?.prepareToPlay()
        self.player = audioPlayer
    }

    func play() {
        guard let player else { return }
        if player.isPlaying {
            player.stop()
        }
        player.currentTime = 0
        player.play()
    }

    func stop() {
        guard let player else { return }
        player.stop()
        player.currentTime = 0
        player.prepareToPlay()
    }
}
