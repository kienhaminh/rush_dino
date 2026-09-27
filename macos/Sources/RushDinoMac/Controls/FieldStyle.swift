import SwiftUI

/// Text field set into a recessed well, ringed in accent while it has focus.
struct WellFieldStyle: TextFieldStyle {
    func _body(configuration: TextField<Self._Label>) -> some View {
        WellField { configuration.textFieldStyle(.plain) }
    }
}

private struct WellField<Content: View>: View {
    @ViewBuilder let content: Content

    @Environment(\.controlSize) private var controlSize
    @FocusState private var focused: Bool

    var body: some View {
        let metrics = ControlMetrics(controlSize)
        content
            .focused($focused)
            .font(.system(size: metrics.font))
            .foregroundStyle(Theme.text, Theme.textSubtle)
            .padding(.horizontal, 9)
            .padding(.vertical, 5)
            .frame(minHeight: metrics.height + metrics.depth)
            .fieldWell(focused: focused, radius: metrics.radius)
    }
}

extension View {
    /// Recessed field background for custom inputs (search bars, text editors).
    func fieldWell(focused: Bool = false, radius: CGFloat = Theme.Radius.md) -> some View {
        modifier(FieldWell(focused: focused, radius: radius))
    }
}

private struct FieldWell: ViewModifier {
    let focused: Bool
    let radius: CGFloat

    @Environment(\.controlPreview) private var preview
    @Environment(\.isEnabled) private var isEnabled

    func body(content: Content) -> some View {
        content
            .background { Well(radius: radius, outline: isEnabled ? Theme.borderStrong : Theme.border) }
            .focusRing(focused || preview == .focused, radius: radius)
            .opacity(isEnabled ? 1 : 0.6)
    }
}

extension TextFieldStyle where Self == WellFieldStyle {
    static var well: WellFieldStyle { WellFieldStyle() }
}
