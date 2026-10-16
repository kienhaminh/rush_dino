import SwiftUI

/// Flat button. `primary` is the view's one filled action (`accent` fill); `secondary` is every other, a hairline outline.
/// A `square` button holds a single symbol.
struct FlatButtonStyle: ButtonStyle {
    enum Kind { case primary, secondary }

    let kind: Kind
    var square = false

    func makeBody(configuration: Configuration) -> some View {
        FlatButton(configuration: configuration, kind: kind, square: square)
    }
}

private struct FlatButton: View {
    let configuration: ButtonStyleConfiguration
    let kind: FlatButtonStyle.Kind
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
        let shape = RoundedRectangle(cornerRadius: metrics.radius)
        configuration.label
            .font(.system(size: metrics.font, weight: .medium))
            .lineLimit(1)
            .foregroundStyle(labelColor)
            .padding(.horizontal, square ? 0 : metrics.padding)
            .frame(minWidth: square ? metrics.height : nil, minHeight: metrics.height)
            .background(face(hovered: hovered, pressed: pressed), in: shape)
            .overlay { if filled == false { shape.strokeBorder(Theme.borderStrong) } }
            .focusRing(isFocused || preview == .focused, radius: metrics.radius)
            .opacity(isEnabled ? 1 : 0.45)
            .contentShape(shape)
            .onHover { hovering = $0 }
            .animation(controlMotion(reduceMotion), value: hovered)
    }

    private var filled: Bool { kind == .primary }

    private var labelColor: Color {
        if filled { return Theme.onAccent }
        return configuration.role == .destructive ? Theme.danger : Theme.text
    }

    private func face(hovered: Bool, pressed: Bool) -> Color {
        if filled { return pressed || hovered ? Theme.accentHover : Theme.accent }
        return configuration.quietFace(hovered: hovered, pressed: pressed)
    }
}

/// Quiet text or icon action: no face until hovered.
struct GhostButtonStyle: ButtonStyle {
    var square = false
    var iconSize: CGFloat?
    var isSelected = false

    func makeBody(configuration: Configuration) -> some View {
        GhostButton(configuration: configuration, square: square, iconSize: iconSize, isSelected: isSelected)
    }
}

private struct GhostButton: View {
    let configuration: ButtonStyleConfiguration
    let square: Bool
    let iconSize: CGFloat?
    let isSelected: Bool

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
        let shape = RoundedRectangle(cornerRadius: metrics.radius)
        configuration.label
            .font(.system(size: metrics.font, weight: .medium))
            .lineLimit(1)
            .foregroundStyle(labelColor(hovered: hovered || pressed || isSelected))
            .padding(.horizontal, square ? 0 : 8)
            .frame(minWidth: square ? iconSize ?? metrics.height : nil, minHeight: iconSize ?? metrics.height)
            .background(configuration.quietFace(hovered: hovered, pressed: pressed), in: shape)
            .focusRing(isFocused || preview == .focused, radius: metrics.radius)
            .opacity(isEnabled ? 1 : 0.45)
            .contentShape(shape)
            .onHover { hovering = $0 }
            .animation(controlMotion(reduceMotion), value: hovered)
    }

    private func labelColor(hovered: Bool) -> Color {
        if configuration.role == .destructive { return Theme.danger }
        if square { return hovered ? Theme.text : Theme.icon }
        return hovered ? Theme.text : Theme.textMuted
    }
}

/// Round button for composer rows: `primary` is the filled send/stop button, `ghost` a quiet icon.
struct CircleButtonStyle: ButtonStyle {
    enum Kind { case primary, ghost }

    let kind: Kind
    var diameter: CGFloat = 30

    func makeBody(configuration: Configuration) -> some View {
        CircleButton(configuration: configuration, kind: kind, diameter: diameter)
    }
}

private struct CircleButton: View {
    let configuration: ButtonStyleConfiguration
    let kind: CircleButtonStyle.Kind
    let diameter: CGFloat

    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.controlPreview) private var preview
    @Environment(\.isFocused) private var isFocused
    @State private var hovering = false

    var body: some View {
        let hovered = isEnabled && (hovering || preview == .hover)
        configuration.label
            .foregroundStyle(glyph(hovered: hovered))
            .frame(width: diameter, height: diameter)
            .background(face(hovered: hovered, pressed: configuration.isPressed), in: Circle())
            .focusRing(isFocused || preview == .focused, radius: diameter / 2)
            .opacity(isEnabled ? 1 : 0.45)
            .contentShape(Circle())
            .onHover { hovering = $0 }
            .animation(controlMotion(reduceMotion), value: hovered)
    }

    private func glyph(hovered: Bool) -> Color {
        kind == .primary ? Theme.onAccent : hovered ? Theme.text : Theme.icon
    }

    private func face(hovered: Bool, pressed: Bool) -> Color {
        switch kind {
        case .primary: pressed || hovered ? Theme.accentHover : Theme.accent
        case .ghost: pressed ? Theme.selection : hovered ? Theme.hover : .clear
        }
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
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.isFocused) private var isFocused
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var hovering = false

    var body: some View {
        let highlighted = isEnabled && (hovering || configuration.isPressed || preview == .hover || preview == .pressed)
        configuration.label
            .foregroundStyle(Theme.accentText)
            .background(highlighted ? Theme.accentSurface : .clear, in: RoundedRectangle(cornerRadius: Theme.Radius.xs))
            .focusRing(isFocused || preview == .focused, radius: Theme.Radius.xs)
            .opacity(isEnabled ? 1 : 0.45)
            .contentShape(Rectangle())
            .onHover { hovering = $0 }
            .animation(controlMotion(reduceMotion), value: highlighted)
    }
}

extension ButtonStyleConfiguration {
    /// Face of a transparent button: tinted by its label's tone, grey when the label is neutral.
    func quietFace(hovered: Bool, pressed: Bool) -> Color {
        if role == .destructive { return pressed ? Theme.danger.opacity(0.16) : hovered ? Theme.dangerSurface : .clear }
        return pressed ? Theme.selection : hovered ? Theme.hover : .clear
    }
}

extension View {
    /// Ring outside the control: a 2 pt gap that shows what is behind, then accent.
    @ViewBuilder func focusRing(_ shown: Bool, radius: CGFloat) -> some View {
        overlay {
            if shown {
                RoundedRectangle(cornerRadius: radius + 4)
                    .strokeBorder(Theme.accent, lineWidth: 2)
                    .padding(-4)
            }
        }
    }
}

extension ButtonStyle where Self == FlatButtonStyle {
    static var primary: FlatButtonStyle { FlatButtonStyle(kind: .primary) }
    static var secondary: FlatButtonStyle { FlatButtonStyle(kind: .secondary) }
    static var primarySquare: FlatButtonStyle { FlatButtonStyle(kind: .primary, square: true) }
    static var secondarySquare: FlatButtonStyle { FlatButtonStyle(kind: .secondary, square: true) }
}

extension ButtonStyle where Self == GhostButtonStyle {
    static var ghost: GhostButtonStyle { GhostButtonStyle() }
    static var icon: GhostButtonStyle { GhostButtonStyle(square: true) }
    static func icon(size: CGFloat) -> GhostButtonStyle { GhostButtonStyle(square: true, iconSize: size) }
}

extension ButtonStyle where Self == CircleButtonStyle {
    static var send: CircleButtonStyle { CircleButtonStyle(kind: .primary) }
    static var circleGhost: CircleButtonStyle { CircleButtonStyle(kind: .ghost) }
    static func send(diameter: CGFloat) -> CircleButtonStyle { CircleButtonStyle(kind: .primary, diameter: diameter) }
    static func circleGhost(diameter: CGFloat) -> CircleButtonStyle { CircleButtonStyle(kind: .ghost, diameter: diameter) }
}

extension ButtonStyle where Self == TextLinkButtonStyle {
    static var textLink: TextLinkButtonStyle { TextLinkButtonStyle() }
}
