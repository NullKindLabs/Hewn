import Combine
import Darwin
import Foundation

@MainActor
final class PromptModels: ObservableObject {
    struct Choice: Identifiable, Equatable, Sendable {
        let id: String
        let name: String
        let url: URL
        let isCustom: Bool
    }

    enum ValidationError: LocalizedError, Equatable, Sendable {
        case invalidURL
        case unsafePath
        case unsupportedFileType
        case notRegularFile
        case unreadableFile(String)
        case invalidGGUF(String)
        case incompatibleModel(String)

        var errorDescription: String? {
            switch self {
            case .invalidURL:
                return "Choose a local model file on this Mac."
            case .unsafePath:
                return "The model file path is not allowed."
            case .unsupportedFileType:
                return "Choose a .gguf model file."
            case .notRegularFile:
                return "The model path must be a regular file, not a symlink, folder, or special file."
            case .unreadableFile(let detail):
                return detail
            case .invalidGGUF(let detail):
                return detail
            case .incompatibleModel(let detail):
                return detail
            }
        }
    }

    static let selectedModelDefaultsKey = "afterquill.promptModel.selectedID"
    static let customModelPathsDefaultsKey = "afterquill.promptModel.customPaths"

    private static let supportedInstalledKinds: Set<String> = ["rewrite", "translate"]
    private static let supportedRuntime = "llama-cli"
    private static let preferredRewriteModelId = "smollm2-360m-instruct-q4km"
    private static let preferredTranslateModelId = "gemma-4-e2b-it-q4_0"
    private static let customIDPrefix = "custom:"
    private static let minimumGGUFBytes: UInt64 = 32
    private static let maxMetadataCount: UInt64 = 65_536
    private static let maxKeyLength: UInt64 = 4_096
    private static let unsupportedArchitectures: Set<String> = ["clip", "whisper"]

    @Published private(set) var choices: [Choice] = []
    @Published private(set) var selectedID: String?

    var selected: Choice? {
        if let selectedID, let match = choices.first(where: { $0.id == selectedID }) {
            return match
        }
        return choices.first
    }

    private let defaults: UserDefaults
    private let blobsDirectory: URL
    private var installedModels: [InstalledModel] = []
    private var customPaths: [String] = []

    init(
        defaults: UserDefaults? = nil,
        dataDir: URL? = nil,
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) {
        let store = defaults ?? .standard
        let root = dataDir ?? Self.defaultDataDir(environment: environment)
        self.defaults = store
        self.blobsDirectory = root.appendingPathComponent("models/blobs/sha256", isDirectory: true)
        self.selectedID = store.string(forKey: Self.selectedModelDefaultsKey)
        self.customPaths = Self.deduplicated(
            (store.stringArray(forKey: Self.customModelPathsDefaultsKey) ?? [])
                .filter { !$0.isEmpty }
        )
        rebuildChoices()
    }

    func select(_ id: String) {
        guard choices.contains(where: { $0.id == id }) else { return }
        selectedID = id
        defaults.set(id, forKey: Self.selectedModelDefaultsKey)
    }

    func refresh(_ installed: [InstalledModel]) {
        installedModels = installed
        rebuildChoices()
    }

    func add(_ url: URL) throws {
        let normalizedURL = try Self.validatedCustomURL(url)
        _ = try Self.validateAndInspectGGUF(at: normalizedURL, expectedSize: nil)

        let path = normalizedURL.path
        if !customPaths.contains(path) {
            customPaths.append(path)
            persistCustomPaths()
        }

        let id = Self.customIDPrefix + path
        selectedID = id
        defaults.set(id, forKey: Self.selectedModelDefaultsKey)
        rebuildChoices()
    }

    func forget(_ id: String) {
        guard id.hasPrefix(Self.customIDPrefix) else { return }
        let path = String(id.dropFirst(Self.customIDPrefix.count))
        guard let index = customPaths.firstIndex(of: path) else { return }

        customPaths.remove(at: index)
        persistCustomPaths()
        rebuildChoices()

        if selectedID == id {
            let fallback = choices.first?.id
            selectedID = fallback
            if let fallback {
                defaults.set(fallback, forKey: Self.selectedModelDefaultsKey)
            } else {
                defaults.removeObject(forKey: Self.selectedModelDefaultsKey)
            }
        }
    }

    private func persistCustomPaths() {
        if customPaths.isEmpty {
            defaults.removeObject(forKey: Self.customModelPathsDefaultsKey)
        } else {
            defaults.set(customPaths, forKey: Self.customModelPathsDefaultsKey)
        }
    }

    private func rebuildChoices() {
        var seenInstalled: Set<String> = []
        let installedEntries = installedModels.compactMap { model -> (model: InstalledModel, choice: Choice)? in
            guard seenInstalled.insert(model.id).inserted else { return nil }
            guard let choice = resolveInstalledChoice(for: model) else { return nil }
            return (model, choice)
        }.sorted { lhs, rhs in
            let lhsRank = Self.installedSortRank(lhs.model)
            let rhsRank = Self.installedSortRank(rhs.model)
            if lhsRank != rhsRank { return lhsRank < rhsRank }
            let byName = lhs.choice.name.localizedCaseInsensitiveCompare(rhs.choice.name)
            if byName != .orderedSame { return byName == .orderedAscending }
            return lhs.choice.id < rhs.choice.id
        }.map(\.choice)

        let customEntries = customPaths.compactMap { resolveCustomChoice(path: $0) }
        let next = installedEntries + customEntries
        if choices != next {
            choices = next
        }
    }

    private func resolveInstalledChoice(for model: InstalledModel) -> Choice? {
        guard Self.supportedInstalledKinds.contains(model.kind),
              model.runtime == Self.supportedRuntime,
              let primary = model.files.first,
              primary.sizeBytes >= Self.minimumGGUFBytes,
              Self.isValidLowercaseSHA256(primary.blobSha256) else {
            return nil
        }

        let blobURL = blobsDirectory.appendingPathComponent(primary.blobSha256, isDirectory: false)
        guard (try? Self.validateAndInspectGGUF(at: blobURL, expectedSize: primary.sizeBytes)) != nil else {
            return nil
        }

        let trimmedName = model.displayName.trimmingCharacters(in: .whitespacesAndNewlines)
        let name = trimmedName.isEmpty ? model.id : trimmedName
        return Choice(id: model.id, name: name, url: blobURL, isCustom: false)
    }

    private func resolveCustomChoice(path: String) -> Choice? {
        let candidate = URL(fileURLWithPath: path, isDirectory: false)
        guard let normalizedURL = try? Self.validatedCustomURL(candidate),
              normalizedURL.path == path,
              (try? Self.validateAndInspectGGUF(at: normalizedURL, expectedSize: nil)) != nil else {
            return nil
        }

        let stem = normalizedURL.deletingPathExtension().lastPathComponent
        let name = stem.isEmpty ? normalizedURL.lastPathComponent : stem
        return Choice(
            id: Self.customIDPrefix + path,
            name: name,
            url: normalizedURL,
            isCustom: true
        )
    }

    private static func installedSortRank(_ model: InstalledModel) -> Int {
        switch (model.kind, model.id) {
        case ("rewrite", preferredRewriteModelId): return 0
        case ("rewrite", _): return 1
        case ("translate", preferredTranslateModelId): return 2
        case ("translate", _): return 3
        default: return 4
        }
    }

    private static func defaultDataDir(environment: [String: String]) -> URL {
        if let override = environment["HEWN_DATA_DIR"], !override.isEmpty {
            return URL(fileURLWithPath: override, isDirectory: true)
        }
        return FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Application Support/dev.nullkind.hewn", isDirectory: true)
    }

    private static func deduplicated(_ paths: [String]) -> [String] {
        var seen: Set<String> = []
        return paths.filter { seen.insert($0).inserted }
    }

    private static func isValidLowercaseSHA256(_ value: String) -> Bool {
        value.utf8.count == 64 && value.utf8.allSatisfy { byte in
            (48...57).contains(byte) || (97...102).contains(byte)
        }
    }

    private static func validatedCustomURL(_ url: URL) throws -> URL {
        guard url.isFileURL else {
            throw ValidationError.invalidURL
        }
        let rawPath = url.path
        guard !rawPath.isEmpty,
              rawPath.hasPrefix("/"),
              !rawPath.utf8.contains(0),
              !rawPath.split(separator: "/").contains("..") else {
            throw ValidationError.unsafePath
        }
        let normalized = url.standardizedFileURL
        guard normalized.isFileURL,
              normalized.path.hasPrefix("/"),
              !normalized.path.utf8.contains(0),
              !normalized.path.split(separator: "/").contains("..") else {
            throw ValidationError.unsafePath
        }
        guard normalized.pathExtension.lowercased() == "gguf" else {
            throw ValidationError.unsupportedFileType
        }
        return normalized
    }

    private struct GGUFMetadata: Equatable, Sendable {
        let version: UInt32
        let tensorCount: UInt64
        let metadataCount: UInt64
        let architecture: String
        let modelType: String?
    }

    private static func validateAndInspectGGUF(at url: URL, expectedSize: UInt64?) throws -> GGUFMetadata {
        let path = url.path
        guard !path.isEmpty, !path.utf8.contains(0) else {
            throw ValidationError.unsafePath
        }

        let fd = path.withCString { Darwin.open($0, O_RDONLY | O_NOFOLLOW | O_NONBLOCK) }
        guard fd >= 0 else {
            let code = errno
            switch code {
            case ELOOP:
                throw ValidationError.notRegularFile
            case ENOENT, ENOTDIR:
                throw ValidationError.unreadableFile("Model file does not exist.")
            case EACCES, EPERM:
                throw ValidationError.unreadableFile("Model file cannot be read.")
            default:
                throw ValidationError.unreadableFile("Cannot open model file (\(String(cString: strerror(code)))).")
            }
        }
        defer { _ = Darwin.close(fd) }

        var info = stat()
        guard Darwin.fstat(fd, &info) == 0 else {
            throw ValidationError.unreadableFile("Cannot inspect model file.")
        }
        guard (info.st_mode & S_IFMT) == S_IFREG else {
            throw ValidationError.notRegularFile
        }
        guard info.st_size >= 0 else {
            throw ValidationError.invalidGGUF("Invalid model file size.")
        }
        let fileSize = UInt64(info.st_size)
        if let expectedSize, fileSize != expectedSize {
            throw ValidationError.invalidGGUF("Installed model blob size does not match its manifest.")
        }
        guard fileSize >= minimumGGUFBytes else {
            throw ValidationError.invalidGGUF("Model file is too small to be a GGUF model.")
        }

        var reader = GGUFReader(fd: fd, fileSize: fileSize)
        return try parseGGUF(reader: &reader)
    }

    private static func parseGGUF(reader: inout GGUFReader) throws -> GGUFMetadata {
        let magic = try reader.readBytes(count: 4)
        guard magic == [0x47, 0x47, 0x55, 0x46] else {
            throw ValidationError.invalidGGUF("Not a GGUF file (missing GGUF magic).")
        }

        let version = try reader.readUInt32LE()
        guard version == 2 || version == 3 else {
            throw ValidationError.invalidGGUF("Unsupported GGUF version \(version).")
        }

        let tensorCount = try reader.readUInt64LE()
        let metadataCount = try reader.readUInt64LE()
        guard metadataCount > 0 else {
            throw ValidationError.invalidGGUF("GGUF file contains no metadata.")
        }
        guard metadataCount <= (reader.remaining / 12) + 1 else {
            throw ValidationError.invalidGGUF("GGUF metadata count exceeds file size.")
        }
        guard metadataCount <= maxMetadataCount else {
            throw ValidationError.invalidGGUF("GGUF metadata count is unreasonably large.")
        }

        var architecture: String?
        var modelType: String?
        for _ in 0..<metadataCount {
            let key = try reader.readString(maxLength: maxKeyLength)
            let valueType = try reader.readUInt32LE()
            switch key {
            case "general.architecture":
                architecture = try reader.readRequiredStringValue(valueType: valueType)
            case "general.type":
                modelType = try reader.readRequiredStringValue(valueType: valueType)
            default:
                try reader.skipValue(valueType: valueType)
            }
        }

        guard let rawArchitecture = architecture?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawArchitecture.isEmpty else {
            throw ValidationError.incompatibleModel("GGUF file is missing general.architecture metadata.")
        }
        let loweredArch = rawArchitecture.lowercased()
        let loweredType = modelType?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if loweredType == "mmproj" || unsupportedArchitectures.contains(loweredArch) {
            throw ValidationError.incompatibleModel("GGUF file is not a local rewrite or translation model (\(rawArchitecture)).")
        }

        return GGUFMetadata(
            version: version,
            tensorCount: tensorCount,
            metadataCount: metadataCount,
            architecture: rawArchitecture,
            modelType: modelType
        )
    }

    private struct GGUFReader {
        private static let maxCapturedStringLength: UInt64 = 1_048_576
        private static let maxStringArrayCount: UInt64 = 4_000_000

        let fd: Int32
        let fileSize: UInt64
        private var pos: UInt64 = 0
        private var buffer = [UInt8](repeating: 0, count: 64 * 1024)
        private var bufferStart = 0
        private var bufferEnd = 0

        init(fd: Int32, fileSize: UInt64) {
            self.fd = fd
            self.fileSize = fileSize
        }

        var remaining: UInt64 {
            fileSize > pos ? fileSize - pos : 0
        }

        private mutating func fillBuffer() throws {
            bufferStart = 0
            bufferEnd = 0
            let capacity = buffer.count
            while true {
                let count = buffer.withUnsafeMutableBytes { raw -> Int in
                    guard let base = raw.baseAddress else { return -1 }
                    return Darwin.read(fd, base, capacity)
                }
                if count > 0 {
                    bufferEnd = count
                    return
                }
                if count == 0 {
                    return
                }
                if errno == EINTR {
                    continue
                }
                throw ValidationError.unreadableFile("Failed while reading GGUF metadata.")
            }
        }

        mutating func readBytes(count: Int) throws -> [UInt8] {
            guard count >= 0 else {
                throw ValidationError.invalidGGUF("Invalid GGUF field length.")
            }
            let needed = UInt64(count)
            guard needed <= remaining else {
                throw ValidationError.invalidGGUF("File ended inside GGUF metadata.")
            }
            if count == 0 { return [] }

            var out = [UInt8]()
            out.reserveCapacity(count)
            while out.count < count {
                if bufferStart == bufferEnd {
                    try fillBuffer()
                    if bufferStart == bufferEnd {
                        throw ValidationError.invalidGGUF("Truncated GGUF metadata.")
                    }
                }
                let available = bufferEnd - bufferStart
                let chunk = min(count - out.count, available)
                out.append(contentsOf: buffer[bufferStart..<(bufferStart + chunk)])
                bufferStart += chunk
                pos += UInt64(chunk)
            }
            return out
        }

        mutating func skipBytes(_ count: UInt64) throws {
            guard count <= remaining else {
                throw ValidationError.invalidGGUF("File ended inside GGUF metadata.")
            }
            let buffered = UInt64(bufferEnd - bufferStart)
            if count <= buffered {
                bufferStart += Int(count)
                pos += count
                return
            }
            let target = pos + count
            guard target <= UInt64(off_t.max) else {
                throw ValidationError.invalidGGUF("GGUF metadata offset overflow.")
            }
            bufferStart = 0
            bufferEnd = 0
            let sought = Darwin.lseek(fd, off_t(target), SEEK_SET)
            guard sought == off_t(target) else {
                throw ValidationError.invalidGGUF("Cannot seek inside GGUF metadata.")
            }
            pos = target
        }

        mutating func readUInt32LE() throws -> UInt32 {
            let b = try readBytes(count: 4)
            return UInt32(b[0])
                | (UInt32(b[1]) << 8)
                | (UInt32(b[2]) << 16)
                | (UInt32(b[3]) << 24)
        }

        mutating func readUInt64LE() throws -> UInt64 {
            let b = try readBytes(count: 8)
            var value: UInt64 = 0
            for idx in 0..<8 {
                value |= UInt64(b[idx]) << (UInt64(idx) * 8)
            }
            return value
        }

        mutating func readString(maxLength: UInt64) throws -> String {
            let length = try readUInt64LE()
            guard length <= maxLength else {
                throw ValidationError.invalidGGUF("GGUF string metadata is unreasonably long.")
            }
            guard length <= remaining else {
                throw ValidationError.invalidGGUF("File ended inside GGUF string.")
            }
            let bytes = try readBytes(count: Int(length))
            guard let text = String(bytes: bytes, encoding: .utf8) else {
                throw ValidationError.invalidGGUF("GGUF string metadata is not valid UTF-8.")
            }
            return text
        }

        mutating func skipString() throws {
            let length = try readUInt64LE()
            try skipBytes(length)
        }

        mutating func readRequiredStringValue(valueType: UInt32) throws -> String {
            guard valueType == 8 else {
                throw ValidationError.invalidGGUF("Expected string GGUF metadata value.")
            }
            return try readString(maxLength: Self.maxCapturedStringLength)
        }

        mutating func skipValue(valueType: UInt32) throws {
            if valueType == 8 {
                try skipString()
                return
            }
            if valueType == 9 {
                let elemType = try readUInt32LE()
                let count = try readUInt64LE()
                if let size = Self.scalarSize(elemType) {
                    let (total, overflow) = size.multipliedReportingOverflow(by: count)
                    guard !overflow else {
                        throw ValidationError.invalidGGUF("GGUF array size overflow.")
                    }
                    try skipBytes(total)
                    return
                }
                if elemType == 8 {
                    guard count <= remaining / 8, count <= Self.maxStringArrayCount else {
                        throw ValidationError.invalidGGUF("GGUF string array exceeds file size.")
                    }
                    for _ in 0..<count {
                        try skipString()
                    }
                    return
                }
                if elemType == 9 {
                    throw ValidationError.invalidGGUF("Nested GGUF arrays are not supported.")
                }
                throw ValidationError.invalidGGUF("Unknown GGUF array element type \(elemType).")
            }
            guard let size = Self.scalarSize(valueType) else {
                throw ValidationError.invalidGGUF("Unknown GGUF metadata value type \(valueType).")
            }
            try skipBytes(size)
        }

        private static func scalarSize(_ valueType: UInt32) -> UInt64? {
            switch valueType {
            case 0, 1, 7: return 1
            case 2, 3: return 2
            case 4, 5, 6: return 4
            case 10, 11, 12: return 8
            default: return nil
            }
        }
    }
}
