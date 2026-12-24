import SwiftUI

/// Approved Afterquill quill-A mark. The `pathData` string is copied exactly from
/// `apps/desktop/src-tauri/icons/afterquill-mark.svg` (viewBox 552 × 448); the dot is the
/// separate circle at (514, 348) r=36 in the same coordinate space. Menu bar template icons,
/// sidebar/setup marks and generated app icons all derive from these approved sources.
enum AfterquillMark {
    static let viewBox = CGRect(x: 0, y: 0, width: 552, height: 448)
    static let pathData = "M2 445 198 41C222-10 299-12 322 41L384 182Q339 193 294 214L259 128 187 288C332 183 483 186 549 166Q540 193 516 225Q494 236 452 241Q474 246 498 247Q464 292 391 310Q414 311 434 306L496 445H386Q382 445 380 441L335 332Q226 332 164 362L129 441Q127 445 122 445ZM59 407Q185 284 410 233Q224 289 59 407Z"
    static let dotCenter = CGPoint(x: 514, y: 348)
    static let dotRadius: CGFloat = 36

    /// Aspect-fit the 552 × 448 mark (path + dot) inside `rect`.
    static func artPath(in rect: CGRect) -> Path {
        parseSVGPath(pathData, transform: fitTransform(in: rect))
    }

    static func dotPath(in rect: CGRect) -> Path {
        let transform = fitTransform(in: rect)
        let center = dotCenter.applying(transform)
        let radius = dotRadius * abs(transform.a)
        var path = Path()
        path.addEllipse(in: CGRect(
            x: center.x - radius,
            y: center.y - radius,
            width: radius * 2,
            height: radius * 2
        ))
        return path
    }

    static func fitTransform(in rect: CGRect) -> CGAffineTransform {
        let scale = min(rect.width / viewBox.width, rect.height / viewBox.height)
        let tx = rect.midX - (viewBox.width * scale) / 2
        let ty = rect.midY - (viewBox.height * scale) / 2
        return CGAffineTransform(a: scale, b: 0, c: 0, d: scale, tx: tx, ty: ty)
    }

    private enum Token {
        case command(Character)
        case number(CGFloat)
    }

    private static func tokenize(_ data: String) -> [Token] {
        let chars = Array(data)
        var tokens: [Token] = []
        var i = 0
        while i < chars.count {
            let c = chars[i]
            if c.isLetter {
                tokens.append(.command(c))
                i += 1
            } else if c == " " || c == "," || c == "\n" || c == "\t" || c == "\r" {
                i += 1
            } else if c.isNumber || c == "-" || c == "+" || c == "." {
                let start = i
                i += 1
                while i < chars.count {
                    let n = chars[i]
                    if n.isNumber || n == "." || n == "e" || n == "E" {
                        i += 1
                    } else if (n == "-" || n == "+") && (chars[i - 1] == "e" || chars[i - 1] == "E") {
                        i += 1
                    } else {
                        break
                    }
                }
                let text = String(chars[start..<i])
                if let value = Double(text) {
                    tokens.append(.number(CGFloat(value)))
                }
            } else {
                i += 1
            }
        }
        return tokens
    }

    private static func parseSVGPath(_ data: String, transform: CGAffineTransform) -> Path {
        let tokens = tokenize(data)
        var index = 0
        var activeCommand: Character?
        var current = CGPoint.zero
        var subpathStart = CGPoint.zero
        var path = Path()

        func hasNumber() -> Bool {
            if index < tokens.count, case .number(_) = tokens[index] { return true }
            return false
        }
        func nextNumber() -> CGFloat? {
            guard index < tokens.count, case .number(let value) = tokens[index] else { return nil }
            index += 1
            return value
        }
        func nextPoint() -> CGPoint? {
            guard let x = nextNumber(), let y = nextNumber() else { return nil }
            return CGPoint(x: x, y: y)
        }
        func mapped(_ point: CGPoint) -> CGPoint {
            point.applying(transform)
        }

        while index < tokens.count {
            if case .command(let command) = tokens[index] {
                index += 1
                if command == "Z" || command == "z" {
                    path.closeSubpath()
                    current = subpathStart
                    activeCommand = nil
                    continue
                }
                activeCommand = command
            }
            guard let command = activeCommand else {
                index += 1
                continue
            }

            switch command {
            case "M", "m":
                guard let first = nextPoint() else {
                    activeCommand = nil
                    continue
                }
                let start = command == "m"
                    ? CGPoint(x: current.x + first.x, y: current.y + first.y)
                    : first
                current = start
                subpathStart = start
                path.move(to: mapped(current))
                while hasNumber() {
                    guard let delta = nextPoint() else { break }
                    current = command == "m"
                        ? CGPoint(x: current.x + delta.x, y: current.y + delta.y)
                        : delta
                    path.addLine(to: mapped(current))
                }
                activeCommand = nil
            case "L", "l":
                while hasNumber() {
                    guard let value = nextPoint() else { break }
                    current = command == "l"
                        ? CGPoint(x: current.x + value.x, y: current.y + value.y)
                        : value
                    path.addLine(to: mapped(current))
                }
                activeCommand = nil
            case "H", "h":
                while let x = nextNumber() {
                    current = CGPoint(x: command == "h" ? current.x + x : x, y: current.y)
                    path.addLine(to: mapped(current))
                }
                activeCommand = nil
            case "V", "v":
                while let y = nextNumber() {
                    current = CGPoint(x: current.x, y: command == "v" ? current.y + y : y)
                    path.addLine(to: mapped(current))
                }
                activeCommand = nil
            case "C", "c":
                while hasNumber() {
                    guard let c1 = nextPoint(), let c2 = nextPoint(), let end = nextPoint() else { break }
                    let control1 = command == "c"
                        ? CGPoint(x: current.x + c1.x, y: current.y + c1.y)
                        : c1
                    let control2 = command == "c"
                        ? CGPoint(x: current.x + c2.x, y: current.y + c2.y)
                        : c2
                    let next = command == "c"
                        ? CGPoint(x: current.x + end.x, y: current.y + end.y)
                        : end
                    path.addCurve(to: mapped(next), control1: mapped(control1), control2: mapped(control2))
                    current = next
                }
                activeCommand = nil
            case "Q", "q":
                while hasNumber() {
                    guard let control = nextPoint(), let end = nextPoint() else { break }
                    let mappedControl = command == "q"
                        ? CGPoint(x: current.x + control.x, y: current.y + control.y)
                        : control
                    let next = command == "q"
                        ? CGPoint(x: current.x + end.x, y: current.y + end.y)
                        : end
                    path.addQuadCurve(to: mapped(next), control: mapped(mappedControl))
                    current = next
                }
                activeCommand = nil
            default:
                activeCommand = nil
            }
        }
        return path
    }
}

struct AfterquillMarkShape: Shape {
    func path(in rect: CGRect) -> Path {
        AfterquillMark.artPath(in: rect)
    }
}

struct AfterquillMarkDotShape: Shape {
    func path(in rect: CGRect) -> Path {
        AfterquillMark.dotPath(in: rect)
    }
}
