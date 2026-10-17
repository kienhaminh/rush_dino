import SwiftUI

/// Size of a control, from the environment's `controlSize`.
struct ControlMetrics {
    let height: CGFloat
    let padding: CGFloat
    let font: CGFloat
    let radius: CGFloat

    init(_ size: ControlSize) {
        switch size {
        case .mini: (height, padding, font, radius) = (20, 8, 11, Theme.Radius.sm)
        case .small: (height, padding, font, radius) = (24, 10, 12, Theme.Radius.sm)
        case .large, .extraLarge: (height, padding, font, radius) = (32, 16, Theme.secondary, Theme.Radius.md)
        default: (height, padding, font, radius) = (28, 12, Theme.secondary, Theme.Radius.md)
        }
    }
}

/// Forces a control state so the headless gallery can render hover, press and focus.
enum ControlPreview {
    case hover, pressed, focused
}

extension EnvironmentValues {
    @Entry var controlPreview: ControlPreview?
}

/// Motion for a control state change; nil under Reduce Motion.
func controlMotion(_ reduceMotion: Bool, _ duration: Double = 0.12) -> Animation? {
    reduceMotion ? nil : .easeOut(duration: duration)
}

/// Filled share of a track.
struct Meter: View {
    let value: Double
    var tone: Tone = .live

    var body: some View {
        let fraction = min(max(value, 0), 1)
        GeometryReader { geometry in
            ZStack(alignment: .leading) {
                Capsule().fill(Theme.border)
                if fraction > 0 {
                    Capsule()
                        .fill(tone.mark)
                        .frame(width: max(geometry.size.width * fraction, 4))
                }
            }
        }
        .frame(height: 4)
        .accessibilityElement()
        .accessibilityValue(Text(fraction, format: .percent.precision(.fractionLength(0))))
    }
}

extension View {
    /// Default button and toggle styles for a subtree. Apply at every hosting boundary (root, sheets).
    func controlKit() -> some View {
        buttonStyle(.secondary).toggleStyle(.slideSwitch)
    }
}
