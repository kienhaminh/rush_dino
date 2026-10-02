import SwiftUI

/// Size of a control's face, from the environment's `controlSize`.
struct ControlMetrics {
    let height: CGFloat
    let padding: CGFloat
    let font: CGFloat
    let radius: CGFloat

    init(_ size: ControlSize) {
        switch size {
        case .mini: (height, padding, font, radius) = (20, 7, 11, Theme.Radius.xs)
        case .small: (height, padding, font, radius) = (24, 10, 12, Theme.Radius.sm)
        case .large, .extraLarge: (height, padding, font, radius) = (32, 14, 14, Theme.Radius.md)
        default: (height, padding, font, radius) = (28, 11, 12.5, Theme.Radius.md)
        }
    }
}

/// Forces a control state so the headless gallery can render hover, press and focus.
enum ControlPreview {
    case hover, pressed, focused
}

extension EnvironmentValues {
    @Entry var controlPreview: ControlPreview?
    /// Set where another control holds the view's one accent; primary keys then render as secondary.
    @Entry var accentYielded = false
}

/// Motion for a control state change; nil under Reduce Motion.
func controlMotion(_ reduceMotion: Bool, _ duration: Double = 0.12) -> Animation? {
    reduceMotion ? nil : .easeOut(duration: duration)
}

/// Shared rounded control surface.
struct KeyCap: View {
    var face: Color
    var outline: Color?
    var radius: CGFloat
    var pressed = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: radius)
        shape.fill(face)
            .overlay { if let outline { shape.strokeBorder(outline, lineWidth: 0.5) } }
            .opacity(pressed ? 0.8 : 1)
    }
}

/// Neutral field and track surface.
struct Well: View {
    var radius: CGFloat
    var fill: Color = Theme.sunken
    var outline: Color = Theme.border

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: radius)
        shape.fill(fill)
            .overlay { shape.strokeBorder(outline) }

    }
}

/// Filled share of a recessed track.
struct Meter: View {
    let value: Double
    var tone: Tone = .live

    var body: some View {
        let fraction = min(max(value, 0), 1)
        GeometryReader { geometry in
            ZStack(alignment: .leading) {
                Well(radius: 3)
                if fraction > 0 {
                    RoundedRectangle(cornerRadius: 3)
                        .fill(tone.mark)
                        .frame(width: max(geometry.size.width * fraction, 6))
                }
            }
        }
        .frame(height: 6)
        .accessibilityElement()
        .accessibilityValue(Text(fraction, format: .percent.precision(.fractionLength(0))))
    }
}

extension View {
    /// Default button and toggle styles for a subtree. Apply at every hosting boundary (root, sheets).
    func controlKit() -> some View {
        buttonStyle(.secondary).toggleStyle(.slideSwitch).environment(\.accentYielded, false)
    }
}
