import AppKit
import SwiftUI

/// RushDino semantic tokens (docs/design.md §2). Flat and tonal: a white `canvas` work area on a grey
/// `chrome` frame; items stand out by an `item` fill instead of borders or shadows, and hairlines
/// (`hair`) only mark structural edges such as the sidebar and drawer edges.
enum Theme {
    /// The window frame and the rail. The content pane sits on it.
    static let chrome = Color(dark: 0x0E0E0E, light: 0xF5F5F5)
    /// The work area: chat, pages and side lists.
    static let canvas = Color(dark: 0x141414, light: 0xFFFFFF)
    static let surface = Color(dark: 0x1F1F1F, light: 0xFFFFFF)
    /// Menus, popovers, sheets and other floating layers.
    static let raised = Color(dark: 0x232323, light: 0xFFFFFF)
    /// Code, traces and logs.
    static let sunken = Color(dark: 0x0E0E0E, light: 0xF3F3F3)
    /// Grey face of a card, grouped list, bubble or row: how an item stands out on `canvas`.
    static let item = Color(dark: 0x1F1F1F, light: 0xF3F3F3)
    static let itemRaised = Color(dark: 0x292929, light: 0xFFFFFF)
    static let fill = Color(dark: 0x2A2A2A, light: 0xECECEC)
    static let selection = Color(dark: 0x2C2C2C, light: 0xE9E9E9)
    static let border = Color(dark: 0x292929, light: 0xE1E1E1)
    static let borderStrong = Color(dark: 0x444444, light: 0xC6C6C6)
    static let text = Color(dark: 0xF5F5F5, light: 0x1C1C1C)
    static let textMuted = Color(dark: 0xA8A8A8, light: 0x626262)
    static let textSubtle = Color(dark: 0x969696, light: 0x6E6E6E)
    static let icon = Color(dark: 0x8D8D8D, light: 0x7E7E7E)
    /// Hairlines: structural dividers (`hair`), control rings (`hair2`) and their hover (`hair3`).
    static let hair = text.opacity(0.09)
    static let hair2 = text.opacity(0.15)
    static let hair3 = text.opacity(0.26)
    /// The one primary action per view: near-black in light, near-white in dark.
    static let primary = Color(dark: 0xF5F5F5, light: 0x1C1C1C)
    static let onPrimary = Color(dark: 0x121212, light: 0xFCFCFC)
    static let primaryHover = Color(dark: 0xDBDBDB, light: 0x363636)
    static let accent = Color(dark: 0x116DD2, light: 0x126FD4)
    static let onAccent = Color(dark: 0xFFFFFF, light: 0xFFFFFF)
    static let accentHover = Color(dark: 0x1784FB, light: 0x0E5CB5)
    /// Tint under a hovered row or button.
    static let hover = text.opacity(0.05)
    /// Tint under a pressed row or button.
    static let press = text.opacity(0.09)
    /// The operator's chat bubble: the accent face in light, accent mixed into `surface` in dark.
    static let userBubble = Color(dark: 0x1C3046, light: 0x126FD4)
    static let onUserBubble = Color.white
    static let accentText = Color(dark: 0x4D9BFF, light: 0x0B6DD3)
    static let accentSurface = Color(dark: 0x122131, light: 0xE5F0FB)
    static let attention = Color(dark: 0xE28600, light: 0xAA6300)
    static let onAttention = Color(dark: 0x121212, light: 0xFFFFFF)
    static let attentionSurface = Color(dark: 0x37270F, light: 0xF2EADE)
    static let attentionFill = Color(dark: 0xE28600, light: 0xAA6300)
    static let success = Color(dark: 0x00BA69, light: 0x00854A)
    static let successFill = Color(dark: 0x00BA69, light: 0x00854A)
    static let successSurface = Color(dark: 0x0F3022, light: 0xDEEEE7)
    static let danger = Color(dark: 0xFF6463, light: 0xCD2834)
    static let dangerSurface = Color(dark: 0x3D2121, light: 0xF6E3E4)

    /// Chart series. The names are historical; values follow `series1`…`series8` (slate blue first):
    /// indigo 1, teal 2, sky 3, purple 4, green 5, amber 6, pink 7, grey 8.
    enum Series {
        static let indigo = Color(dark: 0x8FAAD0, light: 0x4C6D96)
        static let teal = Color(dark: 0x50627A, light: 0x93A7BF)
        static let sky = Color(dark: 0x4D9BFF, light: 0x0B6DD3)
        static let purple = Color(dark: 0xA582FF, light: 0x7547D0)
        static let green = Color(dark: 0x00BA69, light: 0x00854A)
        static let amber = Color(dark: 0xE28600, light: 0xAA6300)
        static let pink = Color(dark: 0xFF6463, light: 0xCD2834)
        static let grey = Color(dark: 0x8D8D8D, light: 0x7E7E7E)
        static let all: [Color] = [indigo, teal, sky, purple, green, amber, pink, grey]
    }

    static let syntaxKeyword = Color(dark: 0xA582FF, light: 0x7547D0)
    static let syntaxString = success
    static let syntaxNumber = attention

    enum Radius {
        static let xs: CGFloat = 4
        static let sm: CGFloat = 6
        static let md: CGFloat = 10
        static let lg: CGFloat = 14
    }

    /// Type scale (pt).
    static let title: CGFloat = 20
    static let headline: CGFloat = 15
    static let body: CGFloat = 14
    static let secondary: CGFloat = 13
    static let micro: CGFloat = 12

    /// Readable column width for the transcript and composer.
    static let column: CGFloat = 768
    /// Max width of a chat bubble.
    static let bubble: CGFloat = column * 0.8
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
            .font(.mono(11, .medium))
            .tracking(0.66)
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
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(text)
                .font(.ui(size == .page ? Theme.body : Theme.secondary, size == .page ? .medium : .regular))
                .foregroundStyle(color ?? (size == .page ? Theme.text : Theme.textSubtle))
            if let count {
                Text(count, format: .number)
                    .font(.ui(Theme.secondary))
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
            .font(.mono(Theme.micro))
            .foregroundStyle(Theme.textMuted)
    }
}

/// Flat card surface shared by rows and panes: a grey `item` face, no border or shadow.
struct CardBackground: ViewModifier {
    var fill: Color = Theme.item
    var radius: CGFloat = Theme.Radius.lg

    func body(content: Content) -> some View {
        content.background(fill, in: RoundedRectangle(cornerRadius: radius))
    }
}

extension View {
    func card(fill: Color = Theme.item, radius: CGFloat = Theme.Radius.lg) -> some View {
        modifier(CardBackground(fill: fill, radius: radius))
    }
}

/// Floating layer (the search palette, the floating chat): a `raised` face, a hairline ring and the
/// one float shadow. Only it and the active segment (`controlShadow`) cast one.
struct FloatingSurface<S: InsettableShape>: ViewModifier {
    let shape: S
    @Environment(\.colorScheme) private var colorScheme

    func body(content: Content) -> some View {
        content
            .background(Theme.raised, in: shape)
            .overlay(shape.strokeBorder(Theme.hair))
            .shadow(color: .black.opacity(colorScheme == .dark ? 0.5 : 0.12), radius: 16, y: 8)
    }
}

extension View {
    func floating(radius: CGFloat = Theme.Radius.lg) -> some View {
        modifier(FloatingSurface(shape: RoundedRectangle(cornerRadius: radius)))
    }

    func floating<S: InsettableShape>(in shape: S) -> some View {
        modifier(FloatingSurface(shape: shape))
    }
}

/// Large page title used by non-chat detail screens.
struct PageTitle: View {
    let text: String
    var count: Int?

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(text)
                .font(.ui(Theme.title, .medium))
                .tracking(-0.2)
                .foregroundStyle(Theme.text)
                .accessibilityAddTraits(.isHeader)
            if let count {
                Text(count, format: .number)
                    .font(.ui(Theme.body))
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
        case .success: Theme.successSurface
        }
    }
}

/// Sentence-case status tag: the tone's text on its surface tint.
struct StatusBadge: View {
    let text: String
    let tone: Tone

    var body: some View {
        Text(text)
            .font(.ui(11, .medium))
            .foregroundStyle(tone.text)
            .padding(.horizontal, 7)
            .frame(height: 20)
            .background(tone.surface, in: RoundedRectangle(cornerRadius: 5))
            .fixedSize()
    }
}

/// `shadowControl`: the one shadow under an active segment.
private struct ControlShadow: ViewModifier {
    @Environment(\.colorScheme) private var colorScheme

    func body(content: Content) -> some View {
        content.shadow(color: .black.opacity(colorScheme == .dark ? 0.24 : 0.06), radius: 1, y: 1)
    }
}

extension View {
    func controlShadow() -> some View { modifier(ControlShadow()) }
}
