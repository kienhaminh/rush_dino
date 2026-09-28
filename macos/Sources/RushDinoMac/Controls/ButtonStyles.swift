import SwiftUI

/// Raised key button. `primary` is the one indigo action on a view; `secondary` is every other.
/// A primary under `accentYielded` renders as secondary.
/// A `square` key holds a single symbol.
struct KeyButtonStyle: ButtonStyle {
    enum Kind { case primary, secondary }

    let kind: Kind
    var square = false

    func makeBody(configuration: Configuration) -> some View {
        KeyButton(configuration: configuration, kind: kind, square: square)
    }
}

private struct KeyButton: View {
    let configuration: ButtonStyleConfiguration
    let kind: KeyButtonStyle.Kind
    let square: Bool

    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.controlSize) private var controlSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.controlPreview) private var preview
    @Environment(\.isFocused) private var isFocused
    @Environment(\.accentYielded) private var accentYielded
    @State private var hovering = false

    var body: some View {
        let metrics = ControlMetrics(controlSize)
        let pressed = isEnabled && (configuration.isPressed || preview == .pressed)
        let hovered = isEnabled && (hovering || preview == .hover)
        configuration.label
            .font(.system(size: metrics.font, weight: .medium))
            .lineLimit(1)
            .foregroundStyle(labelColor)
            .padding(.horizontal, square ? 0 : metrics.padding)
            .frame(minWidth: square ? metrics.height : metrics.height * 2.2, minHeight: metrics.height)
            .offset(y: pressed ? metrics.depth : 0)
            .padding(.bottom, metrics.depth)
            .background {
                KeyCap(
                    face: face(hovered: hovered),
                    highlight: raisedAccent ? Theme.accentHighlight : Theme.keyHighlight,
                    lip: raisedAccent ? Theme.accentLip : Theme.keyLip,
                    outline: raisedAccent ? nil : Theme.borderStrong,
                    radius: metrics.radius,
                    depth: metrics.depth,
                    pressed: pressed
                )
            }
            .focusRing(isFocused || preview == .focused, radius: metrics.radius)
            .opacity(isEnabled ? 1 : 0.45)
            .contentShape(Rectangle())
            .onHover { hovering = $0 }
            .animation(controlMotion(reduceMotion, 0.09), value: pressed)
            .animation(controlMotion(reduceMotion), value: hovered)
    }

    /// A disabled primary drops to a neutral key, so faded indigo never shows.
    private var raisedAccent: Bool { kind == .primary && isEnabled && !accentYielded }

    private var labelColor: Color {
        if raisedAccent { return Theme.onAccent }
        return configuration.role == .destructive ? Theme.danger : Theme.text
    }

    private func face(hovered: Bool) -> Color {
        if raisedAccent { return hovered ? Theme.accentHover : Theme.accent }
        return hovered ? Theme.keyHover : Theme.key
    }
}

/// Quiet text or icon action: no face until hovered, sunk into a well while pressed.
struct GhostButtonStyle: ButtonStyle {
    var square = false

    func makeBody(configuration: Configuration) -> some View {
        GhostButton(configuration: configuration, square: square)
    }
}

private struct GhostButton: View {
    let configuration: ButtonStyleConfiguration
    let square: Bool

    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.controlSize) private var controlSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.controlPreview) private var preview
    @Environment(\.isFocused) private var isFocused
    @State private var hovering = false

    var body: some View {
        let metrics = ControlMetrics(controlSize)
        let pressed = isEnabled && (configuration.isPressed || preview == .pressed)
        let hovered = isEnabled && (hovering || preview == .hover)
        configuration.label
            .font(.system(size: metrics.font, weight: .medium))
            .lineLimit(1)
            .foregroundStyle(labelColor(hovered: hovered || pressed))
            .padding(.horizontal, square ? 0 : metrics.padding * 0.6)
            .frame(minWidth: square ? metrics.height + metrics.depth : nil, minHeight: metrics.height + metrics.depth)
            .background {
                if pressed {
                    Well(radius: metrics.radius, fill: Theme.fill)
                } else if hovered {
                    RoundedRectangle(cornerRadius: metrics.radius).fill(Theme.fill)
                }
            }
            .focusRing(isFocused || preview == .focused, radius: metrics.radius)
            .opacity(isEnabled ? 1 : 0.45)
            .contentShape(Rectangle())
            .onHover { hovering = $0 }
            .animation(controlMotion(reduceMotion), value: hovered)
    }

    private func labelColor(hovered: Bool) -> Color {
        if configuration.role == .destructive { return Theme.danger }
        return hovered ? Theme.text : Theme.textMuted
    }
}

/// Inline link: accent text, underlined while hovered.
struct TextLinkButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        TextLink(configuration: configuration)
    }
}

private struct TextLink: View {
    let configuration: ButtonStyleConfiguration

    @Environment(\.controlPreview) private var preview
    @State private var hovering = false

    var body: some View {
        configuration.label
            .foregroundStyle(Theme.accentText)
            .underline(hovering || preview == .hover)
            .opacity(configuration.isPressed || preview == .pressed ? 0.7 : 1)
            .contentShape(Rectangle())
            .onHover { hovering = $0 }
    }
}

extension View {
    /// Two-tone ring outside the control: a canvas gap, then accent, so it shows on an accent face too.
    @ViewBuilder func focusRing(_ shown: Bool, radius: CGFloat) -> some View {
        overlay {
            if shown {
                RoundedRectangle(cornerRadius: radius + 2)
                    .strokeBorder(Theme.canvas, lineWidth: 2)
                    .padding(-2)
                RoundedRectangle(cornerRadius: radius + 4)
                    .strokeBorder(Theme.accent, lineWidth: 2)
                    .padding(-4)
            }
        }
    }
}

extension ButtonStyle where Self == KeyButtonStyle {
    static var primary: KeyButtonStyle { KeyButtonStyle(kind: .primary) }
    static var secondary: KeyButtonStyle { KeyButtonStyle(kind: .secondary) }
    static var primarySquare: KeyButtonStyle { KeyButtonStyle(kind: .primary, square: true) }
    static var secondarySquare: KeyButtonStyle { KeyButtonStyle(kind: .secondary, square: true) }
}

extension ButtonStyle where Self == GhostButtonStyle {
    static var ghost: GhostButtonStyle { GhostButtonStyle() }
    static var icon: GhostButtonStyle { GhostButtonStyle(square: true) }
}

extension ButtonStyle where Self == TextLinkButtonStyle {
    static var textLink: TextLinkButtonStyle { TextLinkButtonStyle() }
}
