import Foundation

struct TranscriptPrefix: Sendable {
    var count = 0
    var text = ""
    var model: String?

    /// The prefix never stands alone. Retry the complete audio if the tail
    /// is empty, suspect, failed, or came from a different model.
    func finalize(transcribe: (Int) throws -> TranscriptionResponse) throws -> TranscriptionResponse {
        var joined = self
        if count > 0, var tail = try? transcribe(count), joined.append(tail, samples: 0) {
            tail.text = joined.text
            return tail
        }
        return try transcribe(0)
    }

    mutating func append(_ result: TranscriptionResponse, samples: Int) -> Bool {
        let words = result.text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !words.isEmpty, result.reviewReason == nil, result.translationError == nil,
              result.sourceText == nil, result.task != .translateToEnglish,
              model == nil || model == result.modelId else { return false }
        text += (text.isEmpty ? "" : " ") + words
        model = result.modelId
        count += samples
        return true
    }
}
