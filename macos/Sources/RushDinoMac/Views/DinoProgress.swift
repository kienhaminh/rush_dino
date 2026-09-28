import SwiftUI

/// The menu-bar dino head as a progress bar: a faint silhouette that inks in
/// with indigo from the leading edge as `value` goes from 0 to 1.
struct DinoProgress: View {
    let value: Double
    var size: CGFloat = 48

    private static let bounds = MenuBarIconContours.path.boundingBoxOfPath
    private static let feather = 0.12

    var body: some View {
        let edge = min(max(value, 0), 1) * (1 + Self.feather)
        let canvas = MenuBarIconContours.canvas
        ZStack {
            DinoHead().fill(Theme.accent.opacity(0.16), style: FillStyle(eoFill: true))
            DinoHead().fill(Theme.accent, style: FillStyle(eoFill: true))
                .mask {
                    LinearGradient(
                        stops: [
                            .init(color: .black, location: min(max(edge - Self.feather, 0), 1)),
                            .init(color: .clear, location: min(edge, 1)),
                        ],
                        startPoint: UnitPoint(x: Self.bounds.minX / canvas, y: 0.5),
                        endPoint: UnitPoint(x: Self.bounds.maxX / canvas, y: 0.5)
                    )
                }
        }
        .frame(width: size, height: size)
        .accessibilityElement()
        .accessibilityLabel("Loading")
        .accessibilityValue(Text(value, format: .percent.precision(.fractionLength(0))))
    }
}

/// Full-pane loading state. Quick loads show nothing; past a short grace the
/// dino fills toward 90% and holds there until the content replaces it.
struct DinoLoader: View {
    var label: String?
    @State private var shownAt: Date?

    var body: some View {
        VStack(spacing: 12) {
            if let shownAt {
                TimelineView(.animation(minimumInterval: 1.0 / 30)) { context in
                    DinoProgress(value: 0.9 * (1 - exp(-context.date.timeIntervalSince(shownAt) / 1.5)), size: 44)
                }
                if let label {
                    Text(label)
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                }
            }
        }
        .frame(maxWidth: .infinity, minHeight: 200, maxHeight: .infinity)
        .task {
            guard (try? await Task.sleep(for: .milliseconds(300))) != nil else { return }
            shownAt = Date()
        }
    }
}

struct DinoHead: Shape {
    func path(in rect: CGRect) -> Path {
        let scale = CGAffineTransform(translationX: rect.minX, y: rect.minY)
            .scaledBy(x: rect.width / MenuBarIconContours.canvas, y: rect.height / MenuBarIconContours.canvas)
        return Path(MenuBarIconContours.path).applying(scale)
    }
}
