import SwiftUI

extension Color {
    init(rgb: Int) {
        self.init(red: Double(rgb >> 16) / 255, green: Double((rgb >> 8) & 255) / 255,
                  blue: Double(rgb & 255) / 255)
    }
}

// Explicit inputs keep the packaging tool independent of the user's preferences.
struct IconPalette: Equatable {
    let deep, shade, bright, pale, vivid, mid, base, white: Int
    init(_ deep: Int, _ shade: Int, _ bright: Int, _ pale: Int, _ vivid: Int, _ mid: Int, _ base: Int, _ white: Int) {
        self.deep = deep
        self.shade = shade
        self.bright = bright
        self.pale = pale
        self.vivid = vivid
        self.mid = mid
        self.base = base
        self.white = white
    }
    static let seaGlass = Self(0x08191E, 0x183C3D, 0x89EFDA, 0xB4FBE3, 0x41C5B6, 0x148073, 0x043439, 0xEAFFF8)
}

enum LogoFinish: String, CaseIterable {
    case original, mint, lagoon, foam
    static let standard: Self = .mint
    static let key = "afterquill.logoFinish"
    var title: String { rawValue.capitalized }
    func tile(_ palette: IconPalette) -> LinearGradient {
        let pair: (Int, Int)
        switch self {
        case .original: pair = (0x191B20, 0x191B20)
        case .mint: pair = (palette.shade, palette.deep)
        case .lagoon: pair = (palette.pale, palette.vivid)
        case .foam: pair = (palette.mid, palette.base)
        }
        return LinearGradient(colors: [Color(rgb: pair.0), Color(rgb: pair.1)], startPoint: .topLeading, endPoint: .bottomTrailing)
    }
    func mark(_ palette: IconPalette) -> Color {
        switch self {
        case .original: return Color(rgb: 0xF5F6F9)
        case .mint: return Color(rgb: palette.bright)
        case .lagoon: return Color(rgb: palette.deep)
        case .foam: return Color(rgb: palette.white)
        }
    }

    // Dock uses the running process image until quit, then Finder's icon for the bundle.
    // Set Finder metadata only on installed copies, never edit Contents/Resources.
    @MainActor @discardableResult
    func applyToDock(_ palette: IconPalette, bundle: URL = Bundle.main.bundleURL) -> Bool {
        let renderer = ImageRenderer(content: BrandMark(size: 412, finish: self, palette: palette).frame(width: 512, height: 512))
        renderer.scale = 2
        guard let image = renderer.nsImage else { return false }
        NSApp.applicationIconImage = image
        guard bundle.pathExtension == "app" else { return true }
        let folder = bundle.deletingLastPathComponent().standardizedFileURL.path
        let installed = FileManager.default.urls(for: .applicationDirectory, in: [.localDomainMask, .userDomainMask])
        guard installed.contains(where: { folder == $0.standardizedFileURL.path || folder.hasPrefix($0.standardizedFileURL.path + "/") }) else {
            return self == .standard && palette == .seaGlass
        }
        let packaged = self == .standard && palette == .seaGlass
        let customIcon = bundle.appendingPathComponent("Icon\r")
        let key = "afterquill.savedFinderIcon"
        let saved = UserDefaults.standard.string(forKey: key)
        let choice = "\(bundle.path)|\(rawValue)|\(palette.bright)"
        let exists = FileManager.default.fileExists(atPath: customIcon.path)
        if packaged && (!exists || saved == nil) { return true }
        if !packaged && exists && saved == choice { return true }
        guard NSWorkspace.shared.setIcon(packaged ? nil : image, forFile: bundle.path, options: []) else {
            return false
        }
        UserDefaults.standard.set(packaged ? nil : choice, forKey: key)
        return true
    }
}

/// Afterquill app mark: approved quill-A tile with selectable colors (768 × 768
/// design with the 552 × 448 mark at translate(108 160)). Inline vector keeps the sidebar,
/// Setup and Review independent of remote or generated assets.
struct BrandMark: View {
    var size: CGFloat = 24
    var showTile: Bool = true
    var finish: LogoFinish = .standard
    var palette: IconPalette = .seaGlass

    var body: some View {
        let side = max(1, size)
        let scale = side / 768.0
        let markRect = showTile
            ? CGRect(x: 108 * scale, y: 160 * scale, width: 552 * scale, height: 448 * scale)
            : aspectFitRect(in: CGRect(x: 0, y: 0, width: side, height: side))
        ZStack(alignment: .topLeading) {
            if showTile {
                RoundedRectangle(cornerRadius: 172 * scale, style: .continuous)
                    .fill(finish.tile(palette))
                    .frame(width: side, height: side)
            }
            AfterquillMarkShape()
                .fill(showTile ? markColor : Color.primary, style: FillStyle(eoFill: true))
                .frame(width: markRect.width, height: markRect.height)
                .offset(x: markRect.minX, y: markRect.minY)
            AfterquillMarkDotShape()
                .fill(showTile ? markColor : Color.primary)
                .frame(width: markRect.width, height: markRect.height)
                .offset(x: markRect.minX, y: markRect.minY)
        }
        .frame(width: side, height: side)
        .accessibilityHidden(true)
    }

    private var markColor: Color {
        finish.mark(palette)
    }

    private func aspectFitRect(in rect: CGRect) -> CGRect {
        let scale = min(rect.width / AfterquillMark.viewBox.width, rect.height / AfterquillMark.viewBox.height)
        let width = AfterquillMark.viewBox.width * scale
        let height = AfterquillMark.viewBox.height * scale
        return CGRect(x: rect.midX - width / 2, y: rect.midY - height / 2, width: width, height: height)
    }
}
