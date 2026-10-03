import AppKit
import SwiftUI

/// RushDino semantic tokens; values mirror docs/brand/tokens.json
/// (`semantic` with the `nativeSemantic` overrides).
enum Theme {
    /// The window frame: title-bar band and sidebar. The content panel floats on it.
    static let chrome = Color(dark: 0x141516, light: 0xF5F5F5)
    static let canvas = Color(dark: 0x1B1C1E, light: 0xFCFCFC)
    static let surface = Color(dark: 0x222326, light: 0xFFFFFF)
    static let raised = Color(dark: 0x28292C, light: 0xFFFFFF)
    static let sunken = Color(dark: 0x090A0E, light: 0xF3F3F3)
    static let fill = Color(dark: 0x252629, light: 0xF1F1F2)
    static let selection = Color(dark: 0x303134, light: 0xE8E8EA)
    static let border = Color(dark: 0x303134, light: 0xE3E3E5)
    static let borderStrong = Color(dark: 0x3A3B3F, light: 0xD6D6DA)
    static let text = Color(dark: 0xFAFAFA, light: 0x1D1D20)
    static let textMuted = Color(dark: 0xB0B1B5, light: 0x57575B)
    static let textSubtle = Color(dark: 0x98999F, light: 0x67686D)
    static let icon = Color(dark: 0x8B8D93, light: 0x7E8085)
    static let accent = Color(dark: 0x929EFE, light: 0x4749B7)
    static let onAccent = Color(dark: 0x090A0E, light: 0xFFFFFF)
    /// Fill of the primary button, switch and send button: near-black on light, near-white on dark.
    static let control = Color(dark: 0xF3F3F3, light: 0x17181C)
    static let onControl = Color(dark: 0x0F1014, light: 0xFFFFFF)
    /// Tint under a hovered row or button.
    static let hover = text.opacity(0.045)
    static let accentText = Color(dark: 0xB1BCFF, light: 0x3A3B99)
    static let accentSurface = Color(dark: 0x23295A, light: 0xE6EAFF)
    static let attention = Color(dark: 0xF2B361, light: 0x674103)
    static let onAttention = Color(dark: 0x090A0E, light: 0xFFFFFF)
    static let attentionSurface = Color(dark: 0x312008, light: 0xFFF5EA)
    static let attentionFill = Color(dark: 0xE19516, light: 0xC07D05)
    static let success = Color(dark: 0x86D797, light: 0x025A26)
    static let successFill = Color(dark: 0x59C174, light: 0x068E41)
    static let danger = Color(dark: 0xFEA69E, light: 0xAE2228)
    static let dangerSurface = Color(dark: 0x391917, light: 0xFEF4F3)

    static let teal = Color(dark: 0x10C1B2, light: 0x077067)
    static let sky = Color(dark: 0x45B4ED, light: 0x046892)
    static let rose = Color(dark: 0xEE7DAC, light: 0xBA457B)
    static let amber = Color(dark: 0xE19516, light: 0xA16800)
    static let series: [Color] = [accent, teal, amber, rose, sky]

    /// Chart series, in the order of the mock's `--s1`…`--s8`.
    enum Series {
        static let indigo = Color(dark: 0x929EFE, light: 0x5E60E8)
        static let teal = Color(dark: 0x10C1B2, light: 0x09887D)
        static let amber = Color(dark: 0xE19516, light: 0xC07D05)
        static let sky = Color(dark: 0x45B4ED, light: 0x0880B1)
        static let pink = Color(dark: 0xF07AA0, light: 0xC8416F)
        static let green = Color(dark: 0x7CC35A, light: 0x4C9A2A)
        static let purple = Color(dark: 0xB592EE, light: 0x8A55C7)
        static let grey = Color(dark: 0x8B8D93, light: 0x80828A)
        static let all: [Color] = [indigo, teal, amber, sky, pink, green, purple, grey]
    }

    static let syntaxKeyword = Color(dark: 0xB1BCFF, light: 0x3A3B99)
    static let syntaxString = Color(dark: 0x86D797, light: 0x025A26)
    static let syntaxNumber = Color(dark: 0xF2B361, light: 0x845503)

    enum Radius {
        static let xs: CGFloat = 4
        static let sm: CGFloat = 6
        static let md: CGFloat = 8
        static let lg: CGFloat = 12
    }

    /// Type scale (pt).
    static let title: CGFloat = 20
    static let headline: CGFloat = 17
    static let body: CGFloat = 15
    static let secondary: CGFloat = 13
    static let micro: CGFloat = 11

    /// Readable column width for the transcript and composer.
    static let column: CGFloat = 768
    /// Max width of a user message bubble inside the column.
    static let turnWidth: CGFloat = 672
}

extension Color {

    init(dark: UInt32, light: UInt32) {
        let dark = NSColor(hex: dark)
        let light = NSColor(hex: light)
        self.init(nsColor: NSColor(name: nil) { appearance in
            appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? dark : light
        })
    }
}

extension NSColor {
    convenience init(hex: UInt32) {
        self.init(
            srgbRed: CGFloat((hex >> 16) & 0xFF) / 255,
            green: CGFloat((hex >> 8) & 0xFF) / 255,
            blue: CGFloat(hex & 0xFF) / 255,
            alpha: 1
        )
    }
}

/// Tracked-out mono caps label, reserved for gates and alerts ("TOOL REQUEST", "ERROR").
struct Eyebrow: View {
    let text: String
    var color: Color = Theme.textMuted

    var body: some View {
        Text(text.uppercased())
            .font(.system(size: Theme.micro, weight: .semibold, design: .monospaced))
            .tracking(0.8)
            .foregroundStyle(color)
    }
}

/// Sentence-case heading: `page` titles a section of a page, `panel` is a muted label inside a dense panel.
struct SectionTitle: View {
    enum Size { case page, panel }

    let text: String
    var size: Size = .page
    var count: Int?
    var color: Color?

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text(text)
                .font(.system(size: size == .page ? Theme.body : Theme.secondary, weight: .semibold))
                .foregroundStyle(color ?? (size == .page ? Theme.text : Theme.textMuted))
            if let count {
                Text(count, format: .number)
                    .font(.system(size: Theme.secondary))
                    .monospacedDigit()
                    .foregroundStyle(Theme.textSubtle)
            }
        }
    }
}

/// Mono micro line for machine-authored metadata (ids, timestamps, counts).
struct Meta: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: Theme.micro, design: .monospaced))
            .foregroundStyle(Theme.textMuted)
    }
}

/// Bordered card surface shared by rows and panes.
struct CardBackground: ViewModifier {
    var fill: Color = .clear

    func body(content: Content) -> some View {
        content
            .background(fill, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
            .overlay(RoundedRectangle(cornerRadius: Theme.Radius.md).stroke(Theme.border))
    }
}

extension View {
    func card(fill: Color = .clear) -> some View {
        modifier(CardBackground(fill: fill))
    }
}

/// Large page title used by non-chat detail screens.
struct PageTitle: View {
    let text: String
    var count: Int?

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(text).font(.system(size: Theme.title, weight: .semibold))
            if let count {
                Text(count, format: .number)
                    .font(.system(size: Theme.body))
                    .monospacedDigit()
                    .foregroundStyle(Theme.textSubtle)
            }
        }
    }
}

extension View {
    /// Standard gutter around a detail page.
    func pagePadding(_ edges: Edge.Set = .all) -> some View {
        padding(edges.intersection(.horizontal), 32).padding(edges.intersection(.vertical), 16)
    }
}

/// Meaning carried by a status colour.
enum Tone {
    case live, attention, success, danger, neutral

    var text: Color {
        switch self {
        case .live: Theme.accentText
        case .attention: Theme.attention
        case .success: Theme.success
        case .danger: Theme.danger
        case .neutral: Theme.textMuted
        }
    }

    /// Non-text marks such as status dots.
    var mark: Color {
        switch self {
        case .live: Theme.accent
        case .attention: Theme.attentionFill
        case .success: Theme.successFill
        case .danger: Theme.danger
        case .neutral: Theme.borderStrong
        }
    }

    var surface: Color {
        switch self {
        case .live: Theme.accentSurface
        case .attention: Theme.attentionSurface
        case .danger: Theme.dangerSurface
        case .neutral: Theme.fill
        case .success: .clear
        }
    }
}

/// Mono caps status pill; success is outlined, other tones sit on their surface token.
struct StatusBadge: View {
    let text: String
    let tone: Tone

    var body: some View {
        Text(text.uppercased())
            .font(.system(size: 10, weight: .semibold, design: .monospaced))
            .tracking(0.4)
            .foregroundStyle(tone.text)
            .padding(.horizontal, 7)
            .padding(.vertical, 3)
            .background(tone.surface, in: Capsule())
            .overlay {
                if tone == .success {
                    Capsule().strokeBorder(Theme.success.opacity(0.5))
                }
            }
    }
}
