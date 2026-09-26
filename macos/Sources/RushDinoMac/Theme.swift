import SwiftUI

/// RushDino palette: a warm, dark operator console with a moss accent.
enum Theme {
    static let ink = Color(hex: 0x191714)
    static let panel = Color(hex: 0x211E1A)
    static let ridge = Color(hex: 0x2B2722)
    static let muted = Color(hex: 0x262320)
    static let bone = Color(hex: 0xEDE7DC)
    static let ash = Color(hex: 0x9C948A)
    static let moss = Color(hex: 0x8FBF6F)
    static let amber = Color(hex: 0xE3A857)
    static let brick = Color(hex: 0xD06A5A)
    static let gateSurface = Color(hex: 0x241D12)
    static let errorSurface = Color(hex: 0x2E1B17)

    /// Type scale (pt).
    static let title: CGFloat = 20
    static let headline: CGFloat = 17
    static let body: CGFloat = 15
    static let secondary: CGFloat = 13
    static let micro: CGFloat = 11

    /// Readable column width for the transcript and composer.
    static let column: CGFloat = 768
    /// Max width of a single turn inside the column.
    static let turnWidth: CGFloat = 672
}

extension Color {
    init(hex: UInt32) {
        self.init(
            red: Double((hex >> 16) & 0xFF) / 255,
            green: Double((hex >> 8) & 0xFF) / 255,
            blue: Double(hex & 0xFF) / 255
        )
    }
}

/// Tracked-out mono caps label, e.g. "TOOL REQUEST" or a section name.
struct Eyebrow: View {
    let text: String
    var color: Color = Theme.ash

    var body: some View {
        Text(text.uppercased())
            .font(.system(size: Theme.micro, weight: .semibold, design: .monospaced))
            .tracking(0.8)
            .foregroundStyle(color)
    }
}

/// Mono micro line for machine-authored metadata (ids, timestamps, counts).
struct Meta: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: Theme.micro, design: .monospaced))
            .foregroundStyle(Theme.ash)
    }
}

/// Bordered card surface shared by rows and panes.
struct CardBackground: ViewModifier {
    var fill: Color = .clear

    func body(content: Content) -> some View {
        content
            .background(fill, in: RoundedRectangle(cornerRadius: 6))
            .overlay(RoundedRectangle(cornerRadius: 6).stroke(Theme.ridge))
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
            if let count { Meta(text: "· \(count)") }
        }
    }
}
