import SwiftUI

/// Colours of a slide switch; `master` is the Master Switch: indigo while autonomy runs, red when it is off.
struct SwitchPalette {
    var onFill = Theme.accent
    var onEdge = Theme.accentLip
    var onMark = Theme.onAccent
    var offFill = Theme.sunken
    var offEdge = Theme.borderStrong
    var offMark = Theme.textMuted
    var glyph: String?

    static let standard = SwitchPalette()
    static let master = SwitchPalette(
        offFill: Theme.dangerSurface,
        offEdge: Theme.danger,
        offMark: Theme.danger,
        glyph: "power"
    )
}

/// Hardware slide switch: a keyed thumb throws across a recessed track engraved I (on) and O (off).
struct SlideSwitchStyle: ToggleStyle {
    var palette = SwitchPalette.standard

    func makeBody(configuration: Configuration) -> some View {
        Button {
            configuration.isOn.toggle()
        } label: {
            configuration.label
        }
        .buttonStyle(SwitchPress(isOn: configuration.isOn, palette: palette))
        .accessibilityRepresentation {
            Toggle(isOn: configuration.$isOn) { configuration.label }
        }
    }
}

private struct SwitchPress: ButtonStyle {
    let isOn: Bool
    let palette: SwitchPalette

    func makeBody(configuration: Configuration) -> some View {
        SwitchBody(configuration: configuration, isOn: isOn, palette: palette)
    }
}

private struct SwitchBody: View {
    let configuration: ButtonStyleConfiguration
    let isOn: Bool
    let palette: SwitchPalette

    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.controlSize) private var controlSize
    @Environment(\.controlPreview) private var preview
    @Environment(\.isFocused) private var isFocused
    @Environment(\.labelsVisibility) private var labelsVisibility
    @State private var hovering = false

    var body: some View {
        HStack(spacing: 8) {
            if labelsVisibility != .hidden { configuration.label }
            SwitchTrack(
                isOn: isOn,
                size: controlSize,
                palette: palette,
                pressed: isEnabled && (configuration.isPressed || preview == .pressed),
                hovered: isEnabled && (hovering || preview == .hover)
            )
            .focusRing(isFocused || preview == .focused, radius: SwitchGeometry(controlSize).radius)
        }
        .opacity(isEnabled ? 1 : 0.45)
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
    }
}

struct SwitchGeometry {
    let width: CGFloat
    let height: CGFloat
    let inset: CGFloat = 2
    let depth: CGFloat

    init(_ size: ControlSize) {
        switch size {
        case .mini: (width, height, depth) = (26, 15, 1.5)
        case .small: (width, height, depth) = (30, 17, 1.5)
        case .large, .extraLarge: (width, height, depth) = (46, 26, 2)
        default: (width, height, depth) = (36, 20, 2)
        }
    }

    var radius: CGFloat { (height * 0.32).rounded() }
    var thumbWidth: CGFloat { (width * 0.52).rounded() }
    var thumbHeight: CGFloat { height - inset * 2 }
    /// Width of the track left uncovered by the thumb, where the I or O mark shows.
    var exposed: CGFloat { width - inset * 2 - thumbWidth }
}

struct SwitchTrack: View {
    let isOn: Bool
    var size: ControlSize = .regular
    var palette = SwitchPalette.standard
    var pressed = false
    var hovered = false

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let geometry = SwitchGeometry(size)
        let shape = RoundedRectangle(cornerRadius: geometry.radius)
        let markSize = (geometry.height * 0.38).rounded()
        ZStack(alignment: .leading) {
            if isOn {
                shape.fill(palette.onFill)
                    .overlay { shape.strokeBorder(palette.onEdge) }
                    .overlay { InnerEdge(color: palette.onEdge, radius: geometry.radius - 1, edge: .top).padding(1) }
            } else {
                Well(radius: geometry.radius, fill: palette.offFill, outline: palette.offEdge)
            }
            Capsule()
                .fill(palette.onMark)
                .frame(width: 1.5, height: markSize)
                .offset(x: geometry.inset + geometry.exposed / 2 - 0.75)
                .opacity(isOn ? 1 : 0)
            Circle()
                .strokeBorder(palette.offMark, lineWidth: 1.5)
                .frame(width: markSize, height: markSize)
                .offset(x: geometry.width - geometry.inset - geometry.exposed / 2 - markSize / 2)
                .opacity(isOn ? 0 : 1)
            thumb(geometry)
                .offset(x: isOn ? geometry.width - geometry.inset - geometry.thumbWidth : geometry.inset)
        }
        .frame(width: geometry.width, height: geometry.height)
        .animation(controlMotion(reduceMotion, 0.16), value: isOn)
        .animation(controlMotion(reduceMotion, 0.09), value: pressed)
    }

    private func thumb(_ geometry: SwitchGeometry) -> some View {
        let radius = max(geometry.radius - 2, 2)
        return ZStack {
            if let glyph = palette.glyph {
                Image(systemName: glyph)
                    .font(.system(size: geometry.thumbHeight * 0.42, weight: .bold))
                    .foregroundStyle(Theme.thumbMark)
            }
        }
        .frame(width: geometry.thumbWidth, height: geometry.thumbHeight - geometry.depth)
        .offset(y: pressed ? geometry.depth : 0)
        .frame(height: geometry.thumbHeight, alignment: .top)
        .background {
            KeyCap(
                face: hovered ? Theme.thumbHover : Theme.thumb,
                highlight: Theme.thumb,
                lip: Theme.thumbLip,
                outline: Theme.thumbLip,
                radius: radius,
                depth: geometry.depth,
                pressed: pressed
            )
        }
    }
}

/// Tick box: an empty well, or a small indigo key with a check drawn into it.
struct TickBoxStyle: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View {
        Button {
            configuration.isOn.toggle()
        } label: {
            configuration.label
        }
        .buttonStyle(TickPress(isOn: configuration.isOn))
        .accessibilityRepresentation {
            Toggle(isOn: configuration.$isOn) { configuration.label }
        }
    }
}

private struct TickPress: ButtonStyle {
    let isOn: Bool

    func makeBody(configuration: Configuration) -> some View {
        TickBody(configuration: configuration, isOn: isOn)
    }
}

private struct TickBody: View {
    let configuration: ButtonStyleConfiguration
    let isOn: Bool

    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.controlSize) private var controlSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.controlPreview) private var preview
    @Environment(\.isFocused) private var isFocused
    @Environment(\.labelsVisibility) private var labelsVisibility
    @State private var hovering = false

    var body: some View {
        let side: CGFloat = controlSize == .mini ? 12 : controlSize == .small ? 13 : 15
        let pressed = isEnabled && (configuration.isPressed || preview == .pressed)
        let hovered = isEnabled && (hovering || preview == .hover)
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            box(side: side, pressed: pressed, hovered: hovered)
                .alignmentGuide(.firstTextBaseline) { $0.height * 0.8 }
            if labelsVisibility != .hidden { configuration.label }
        }
        .opacity(isEnabled ? 1 : 0.45)
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
        .animation(controlMotion(reduceMotion, 0.16), value: isOn)
    }

    private func box(side: CGFloat, pressed: Bool, hovered: Bool) -> some View {
        ZStack(alignment: .top) {
            if isOn {
                KeyCap(
                    face: hovered ? Theme.accentHover : Theme.accent,
                    highlight: Theme.accentHighlight,
                    lip: Theme.accentLip,
                    outline: nil,
                    radius: Theme.Radius.xs,
                    depth: 1.5,
                    pressed: pressed
                )
            } else {
                Well(
                    radius: Theme.Radius.xs,
                    fill: pressed ? Theme.fill : Theme.sunken,
                    outline: hovered ? Theme.textMuted : Theme.borderStrong
                )
            }
            TickMark()
                .trim(from: 0, to: isOn ? 1 : 0)
                .stroke(Theme.onAccent, style: StrokeStyle(lineWidth: 1.8, lineCap: .round, lineJoin: .round))
                .frame(width: side, height: side - 1.5)
                .offset(y: pressed ? 1.5 : 0)
        }
        .frame(width: side, height: side)
        .focusRing(isFocused || preview == .focused, radius: Theme.Radius.xs)
    }
}

private struct TickMark: Shape {
    func path(in rect: CGRect) -> Path {
        Path { path in
            path.move(to: CGPoint(x: rect.width * 0.26, y: rect.height * 0.52))
            path.addLine(to: CGPoint(x: rect.width * 0.44, y: rect.height * 0.7))
            path.addLine(to: CGPoint(x: rect.width * 0.76, y: rect.height * 0.32))
        }
    }
}

extension ToggleStyle where Self == SlideSwitchStyle {
    static var slideSwitch: SlideSwitchStyle { SlideSwitchStyle() }
    static var masterSwitch: SlideSwitchStyle { SlideSwitchStyle(palette: .master) }
}

extension ToggleStyle where Self == TickBoxStyle {
    static var tickBox: TickBoxStyle { TickBoxStyle() }
}
