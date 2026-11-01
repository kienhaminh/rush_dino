import SwiftUI

private struct HintValue {
    let text: String
    let anchor: Anchor<CGRect>
}

private struct HintKey: PreferenceKey {
    static let defaultValue: HintValue? = nil

    static func reduce(value: inout HintValue?, nextValue: () -> HintValue?) {
        value = value ?? nextValue()
    }
}

/// Publishes a hint for the nearest `hintHost()` once the pointer rests on the control.
private struct HoverHint: ViewModifier {
    let text: String

    @State private var shown = false
    @State private var pending: Task<Void, Never>?

    func body(content: Content) -> some View {
        content
            .onHover { inside in
                pending?.cancel()
                guard inside else {
                    shown = false
                    return
                }
                pending = Task {
                    try? await Task.sleep(for: .milliseconds(400))
                    if !Task.isCancelled { shown = true }
                }
            }
            .simultaneousGesture(TapGesture().onEnded {
                pending?.cancel()
                shown = false
            })
            .onDisappear {
                pending?.cancel()
                shown = false
            }
            .anchorPreference(key: HintKey.self, value: .bounds) { shown ? HintValue(text: text, anchor: $0) : nil }
            .accessibilityLabel(text)
    }
}

/// Draws published hints above everything in its subtree: over the
/// control, or under it when there is no room above.
private struct HintHost: ViewModifier {
    private static let gap: CGFloat = 6
    private static let room: CGFloat = 32
    private static let halfWidth: CGFloat = 110

    /// Centers on the control, or pins to its edge near the host's sides.
    private static func horizontal(_ rect: CGRect, in width: CGFloat) -> (alignment: HorizontalAlignment, x: CGFloat) {
        if rect.midX < halfWidth { return (.leading, rect.minX) }
        if rect.midX > width - halfWidth { return (.trailing, rect.maxX) }
        return (.center, rect.midX)
    }

    func body(content: Content) -> some View {
        content.overlayPreferenceValue(HintKey.self) { hint in
            GeometryReader { proxy in
                if let hint {
                    let rect = proxy[hint.anchor]
                    let above = rect.minY >= Self.room
                    let edge = Self.horizontal(rect, in: proxy.size.width)
                    Color.clear
                        .frame(width: 1, height: 1)
                        .overlay(alignment: Alignment(horizontal: edge.alignment, vertical: above ? .bottom : .top)) {
                            HintChip(text: hint.text)
                        }
                        .position(x: edge.x, y: above ? rect.minY - Self.gap : rect.maxY + Self.gap)
                }
            }
            .allowsHitTesting(false)
        }
    }
}

private struct HintChip: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: Theme.micro, weight: .medium))
            .foregroundStyle(Theme.text)
            .lineLimit(1)
            .truncationMode(.tail)
            .frame(maxWidth: 200)
            .padding(.horizontal, 7)
            .padding(.vertical, 4)
            .background(Theme.border, in: RoundedRectangle(cornerRadius: Theme.Radius.sm))
            .overlay(RoundedRectangle(cornerRadius: Theme.Radius.sm).stroke(Theme.border))
            .fixedSize()
    }
}

extension View {
    func hoverHint(_ text: String) -> some View {
        modifier(HoverHint(text: text))
    }

    func hintHost() -> some View {
        modifier(HintHost())
    }
}
