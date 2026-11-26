import SwiftUI

/// Slide switch: a round thumb on a pill track; `accent` fill when on, a `hair3` track when off.
struct SlideSwitchStyle: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View {
        Button {
            configuration.isOn.toggle()
        } label: {
            configuration.label
        }
        .buttonStyle(SwitchPress(isOn: configuration.isOn))
        .accessibilityRepresentation {
            Toggle(isOn: configuration.$isOn) { configuration.label }
        }
    }
}

private struct SwitchPress: ButtonStyle {
    let isOn: Bool

    func makeBody(configuration: Configuration) -> some View {
        SwitchBody(configuration: configuration, isOn: isOn)
    }
}

private struct SwitchBody: View {
    let configuration: ButtonStyleConfiguration
    let isOn: Bool

    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.controlSize) private var controlSize
    @Environment(\.controlPreview) private var preview
    @Environment(\.isFocused) private var isFocused
    @Environment(\.labelsVisibility) private var labelsVisibility

    var body: some View {
        HStack(spacing: 8) {
            if labelsVisibility != .hidden { configuration.label }
            SwitchTrack(isOn: isOn, size: controlSize, pressed: isEnabled && (configuration.isPressed || preview == .pressed))
                .focusRing(isFocused || preview == .focused, radius: SwitchGeometry(controlSize).height / 2)
        }
        .opacity(isEnabled ? 1 : 0.45)
        .contentShape(Rectangle())
    }
}

struct SwitchGeometry {
    let width: CGFloat
    let height: CGFloat
    let inset: CGFloat = 2

    init(_ size: ControlSize) {
        switch size {
        case .mini: (width, height) = (24, 14)
        case .small: (width, height) = (27, 16)
        case .large, .extraLarge: (width, height) = (36, 22)
        default: (width, height) = (30, 18)
        }
    }

    var thumb: CGFloat { height - inset * 2 }
}

struct SwitchTrack: View {
    let isOn: Bool
    var size: ControlSize = .regular
    var pressed = false

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let geometry = SwitchGeometry(size)
        ZStack(alignment: .leading) {
            Capsule().fill(isOn ? (pressed ? Theme.accentHover : Theme.accent) : (pressed ? Theme.borderStrong : Theme.hair3))
            Circle()
                .fill(isOn ? Theme.onAccent : Color.white)
                .shadow(color: .black.opacity(0.25), radius: 1, y: 1)
                .frame(width: geometry.thumb, height: geometry.thumb)
                .offset(x: isOn ? geometry.width - geometry.inset - geometry.thumb : geometry.inset)
        }
        .frame(width: geometry.width, height: geometry.height)
        .animation(controlMotion(reduceMotion), value: isOn)
    }
}

/// Tick box: an outlined square, or an `accent` square with a check.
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
        let side: CGFloat = controlSize == .mini ? 12 : controlSize == .small ? 14 : 16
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
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.xs)
        return ZStack {
            if isOn {
                shape.fill(pressed || hovered ? Theme.accentHover : Theme.accent)
            } else {
                shape.fill(pressed ? Theme.press : Theme.surface)
                    .overlay { shape.strokeBorder(hovered || pressed ? Theme.textMuted : Theme.borderStrong) }
            }
            TickMark()
                .trim(from: 0, to: isOn ? 1 : 0)
                .stroke(Theme.onAccent, style: StrokeStyle(lineWidth: 1.8, lineCap: .round, lineJoin: .round))
                .frame(width: side, height: side - 1.5)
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
}

extension ToggleStyle where Self == TickBoxStyle {
    static var tickBox: TickBoxStyle { TickBoxStyle() }
}
