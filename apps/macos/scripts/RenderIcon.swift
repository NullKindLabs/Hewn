import SwiftUI

/// Compile the same vector artwork and default finish used by the running app.
@main
struct RenderIcon {
    @MainActor static func main() throws {
        let output = URL(fileURLWithPath: CommandLine.arguments[1])
        for points in [16, 32, 128, 256, 512] {
            for scale in [1, 2] {
                let suffix = scale == 2 ? "@2x" : ""
                let name = "icon_\(points)x\(points)\(suffix).png"
                let tile = BrandMark(size: 412, finish: .standard, palette: .seaGlass).frame(width: 512, height: 512)
                let renderer = ImageRenderer(content: tile)
                renderer.scale = CGFloat(points * scale) / 512
                guard let image = renderer.cgImage, image.width == points * scale,
                      let data = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])
                else { throw CocoaError(.fileWriteUnknown) }
                try data.write(to: output.appendingPathComponent(name))
            }
        }
    }
}
