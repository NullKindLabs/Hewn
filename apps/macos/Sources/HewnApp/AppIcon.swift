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

    // Update only the running process Dock image; never write Icon\r / Finder metadata into the
    // signed app bundle (EXC_GUARD faults inside NSWorkspace.setIcon were observed on macOS 27.0.1,
    // and custom bundle icons break strict codesign verification).
    @MainActor private static var lastAppliedKey: String?

    @MainActor @discardableResult
    func applyToDock(_ palette: IconPalette) -> Bool {
        let savedKey = "afterquill.savedFinderIcon"
        if UserDefaults.standard.object(forKey: savedKey) != nil {
            UserDefaults.standard.removeObject(forKey: savedKey)
        }
        let effectiveKey = self == .original ? rawValue : "\(rawValue)|\(palette.bright)"
        if Self.lastAppliedKey == effectiveKey { return true }
        if self == .standard && palette == .seaGlass {
            // Load the packaged icon explicitly so any leftover Icon\r from alpha.10 is not shown.
            if let url = Bundle.main.url(forResource: "icon", withExtension: "icns"),
               let packaged = NSImage(contentsOf: url) {
                NSApp.applicationIconImage = packaged
            } else {
                NSApp.applicationIconImage = nil
            }
            Self.lastAppliedKey = effectiveKey
            return true
        }
        let renderer = ImageRenderer(content: BrandMark(size: 412, finish: self, palette: palette).frame(width: 512, height: 512))
        renderer.scale = 2
        guard let cg = renderer.cgImage else { return false }
        let rep = NSBitmapImageRep(cgImage: cg)
        rep.size = NSSize(width: 512, height: 512)
        let image = NSImage(size: NSSize(width: 512, height: 512))
        image.addRepresentation(rep)
        NSApp.applicationIconImage = image
        Self.lastAppliedKey = effectiveKey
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
