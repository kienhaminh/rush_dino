import SwiftUI

/// Size of a control's face, from the environment's `controlSize`.
struct ControlMetrics {
    let height: CGFloat
    let padding: CGFloat
    let font: CGFloat
    let depth: CGFloat
    let radius: CGFloat

    init(_ size: ControlSize) {
        switch size {
        case .mini: (height, padding, font, depth, radius) = (17, 7, 11, 1.5, Theme.Radius.xs)
        case .small: (height, padding, font, depth, radius) = (21, 10, 12, 2, Theme.Radius.sm)
        case .large, .extraLarge: (height, padding, font, depth, radius) = (30, 16, 14, 2.5, Theme.Radius.md)
        default: (height, padding, font, depth, radius) = (25, 13, 13, 2, Theme.Radius.md)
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

/// Raised key: an outlined face resting on an unstroked lip. A pressed key sinks onto its lip.
struct KeyCap: View {
    var face: Color
    var highlight: Color
    var lip: Color
    var outline: Color?
    var radius: CGFloat
    var depth: CGFloat
    var pressed = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: radius)
        ZStack(alignment: .top) {
            shape.fill(lip)
                .padding(.top, depth)
            shape.fill(face)
                .overlay { if let outline { shape.strokeBorder(outline) } }
                .overlay {
                    let inset: CGFloat = outline == nil ? 0 : 1
                    InnerEdge(color: highlight, radius: radius - inset, edge: .top).padding(inset)
                }
                .padding(.bottom, depth)
                .offset(y: pressed ? depth : 0)
        }
    }
}

/// Recessed channel for fields, tracks and meters: shaded under its top edge, lit along the bottom.
struct Well: View {
    var radius: CGFloat
    var fill: Color = Theme.sunken
    var outline: Color = Theme.border
    var shade: Color = Theme.wellShade

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: radius)
        shape.fill(fill)
            .overlay { shape.strokeBorder(outline) }
            .overlay { InnerEdge(color: shade, radius: radius - 1, edge: .top).padding(1) }
            .overlay { InnerEdge(color: Theme.wellLight, radius: radius - 1, edge: .bottom).padding(1) }
    }
}

/// One-point line along the top or bottom inside a rounded shape, including its corner arcs.
struct InnerEdge: View {
    let color: Color
    let radius: CGFloat
    let edge: VerticalEdge

    var body: some View {
        RoundedRectangle(cornerRadius: max(radius, 0))
            .strokeBorder(color, lineWidth: 1)
            .mask(alignment: edge == .top ? .top : .bottom) {
                Rectangle().frame(height: max(radius * 0.6, 1.5))
            }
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
