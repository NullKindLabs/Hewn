import SwiftUI

extension StudioTheme {
    static let key = "afterquill.studioTheme"
    static let overrideKey = "afterquill.useAccentOverride"

    var title: String { self == .seaGlass ? "Sea Glass" : rawValue.capitalized }
    private var colors: (night: Int, day: Int, glow: Int, ink: Int) {
        switch self {
        case .seaGlass: return (0x0E171F, 0xEFF8F7, 0x90DCD9, 0x08636B)
        case .graphite: return (0x151619, 0xF5F5F6, 0xE1E5EB, 0x383E4B)
        case .iris: return (0x191628, 0xF6F3FF, 0xC0B4FF, 0x5941A1)
        case .ember: return (0x211814, 0xFFF6EB, 0xFFB282, 0x903E18)
        case .tide: return (0x0B1930, 0xEFF6FF, 0x8CC7FF, 0x185B98)
        }
    }

    var iconPalette: IconPalette {
        switch self {
        case .seaGlass: return .seaGlass
        case .graphite: return .init(0x101318, 0x39414C, 0xD8E1EA, 0xF1F4F8, 0x94A4BA, 0x59687C, 0x232A36, 0xFAFBFF)
        case .iris: return .init(0x17132B, 0x413361, 0xC6B5FF, 0xE4D9FF, 0x9D84F8, 0x7454BC, 0x302058, 0xFBF6FF)
        case .ember: return .init(0x251211, 0x583126, 0xFFB382, 0xFFE0B4, 0xFF9057, 0xB45028, 0x541F18, 0xFFF8EB)
        case .tide: return .init(0x091931, 0x1D4269, 0x90D1FF, 0xC5EEFF, 0x52A7FF, 0x226AB4, 0x102E62, 0xEFFAFF)
        }
    }

    func base(_ dark: Bool) -> Color { Color(rgb: dark ? colors.night : colors.day) }
    func ink(_ dark: Bool) -> Color { Color(rgb: dark ? colors.glow : colors.ink) }
    func background(_ dark: Bool) -> RadialGradient {
        RadialGradient(colors: [ink(dark).opacity(dark ? 0.18 : 0.12), .clear],
                       center: .topTrailing, startRadius: 0, endRadius: 860)
    }
}

struct StudioInk: Sendable {
    var theme: StudioTheme = .seaGlass
    var override: AccentPreference?

    func palette(isDark: Bool) -> AccentPalette {
        if let override { return override.palette(isDark: isDark) }
        return AccentPalette(primaryFill: theme.ink(isDark),
                             primaryLabel: isDark ? theme.base(true) : .white,
                             wave: theme.ink(true))
    }
}

struct StudioPicker: View {
    @Environment(\.colorScheme) private var scheme
    @AppStorage(StudioTheme.key) private var raw = ""
    @AppStorage(LogoFinish.key) private var finish = LogoFinish.standard
    @AppStorage(StudioTheme.overrideKey) private var custom = false
    @ObservedObject var state: AppState
    @State private var hoveredTheme: StudioTheme?
    @State private var hoveredIcon: LogoFinish?

    var body: some View {
        let dark = scheme == .dark
        let current = StudioTheme.resolve(raw)
        VStack(alignment: .leading, spacing: 14) {
            Text("Color theme").font(.headline)
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 96), spacing: 10)], spacing: 12) {
                ForEach(StudioTheme.allCases, id: \.self) { theme in
                    let selected = current == theme
                    Button {
                        raw = theme.rawValue
                        custom = false
                    } label: {
                        VStack(spacing: 8) {
                            ZStack(alignment: .leading) {
                                theme.base(dark)
                                theme.background(dark)
                                HStack(spacing: 8) {
                                    VStack(spacing: 5) {
                                        ForEach(0..<3) { i in
                                            Capsule().fill(theme.ink(dark).opacity(i == 0 ? 0.85 : 0.22)).frame(width: 14, height: 4)
                                        }
                                    }.frame(width: 28, height: 64).background(theme.ink(dark).opacity(0.09))
                                    VStack(alignment: .leading, spacing: 6) {
                                        Image(systemName: "waveform").foregroundStyle(theme.ink(dark))
                                        Capsule().fill(Color.primary.opacity(0.45)).frame(width: 35, height: 3)
                                        Capsule().fill(theme.ink(dark)).frame(width: 25, height: 7)
                                    }
                                }
                            }
                            .frame(height: 64)
                            .clipShape(RoundedRectangle(cornerRadius: 11))
                            .modifier(TileGlass(radius: 11, selected: selected, hovered: hoveredTheme == theme, tint: theme.ink(dark)))
                            HStack(spacing: 3) {
                                if selected { Image(systemName: "checkmark") }
                                Text(theme.title)
                            }.font(.system(size: 12, weight: selected ? .semibold : .regular))
                        }.contentShape(Rectangle())
                    }.buttonStyle(.plain)
                        .onHover { inside in
                            if inside { hoveredTheme = theme }
                            else if hoveredTheme == theme { hoveredTheme = nil }
                        }
                        .accessibilityLabel(theme.title)
                        .accessibilityAddTraits(selected ? .isSelected : [])
                }
            }
            Picker("Accent", selection: Binding<AccentPreference?>(
                get: { custom || raw.isEmpty ? state.appSettings.accent : nil },
                set: { value in
                    if raw.isEmpty { raw = current.rawValue }
                    if let value { state.setAccent(value) }
                    custom = value != nil
                })) {
                Text("Match theme").tag(AccentPreference?.none)
                ForEach(AccentPreference.allCases) { color in Text(color.displayName).tag(Optional(color)) }
            }.fixedSize()
            Divider()
            Text("App icon").font(.headline)
            HStack(spacing: 12) {
                ForEach(LogoFinish.allCases, id: \.self) { option in
                    Button { finish = option } label: {
                        VStack(spacing: 7) {
                            BrandMark(size: 48, finish: option, palette: current.iconPalette)
                                .padding(4)
                                .modifier(TileGlass(radius: 15, selected: finish == option, hovered: hoveredIcon == option, tint: current.ink(dark)))
                            Text(option.title).font(.caption)
                        }.frame(width: 76).contentShape(Rectangle())
                    }.buttonStyle(.plain)
                        .onHover { inside in
                            if inside { hoveredIcon = option }
                            else if hoveredIcon == option { hoveredIcon = nil }
                        }
                        .accessibilityLabel(option.title)
                        .accessibilityAddTraits(finish == option ? .isSelected : [])
                }
            }
            Text("Mint, Lagoon and Foam follow your theme in the sidebar and Dock while running. Original stays black and white.").font(.caption).quietInk()
        }
    }
}

// Use the same bounds for hover and selection. Labels stay clickable outside the rim.
private struct TileGlass: ViewModifier {
    let radius: CGFloat
    let selected: Bool
    let hovered: Bool
    let tint: Color
    @Environment(\.hewnReduceMotion) private var reduced
    @Environment(\.accessibilityReduceTransparency) private var solid

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        let active = hovered && !selected
        return content.overlay {
            if active && !solid {
                GlassLens(moving: !reduced).padding(-3).clipShape(shape)
            }
            shape.strokeBorder(selected ? tint : active ? tint.opacity(0.65) : Color.primary.opacity(0.12),
                               lineWidth: selected ? 2 : 1)
                .allowsHitTesting(false)
        }
        .animation(reduced ? nil : .easeOut(duration: 0.15), value: active)
    }
}
