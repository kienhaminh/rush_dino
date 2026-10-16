import SwiftUI

/// Text field on a surface with a hairline outline, ringed in accent while it has focus.
struct FieldStyle: TextFieldStyle {
    func _body(configuration: TextField<Self._Label>) -> some View {
        Field { configuration.textFieldStyle(.plain) }
    }
}

private struct Field<Content: View>: View {
    @ViewBuilder let content: Content

    @Environment(\.controlSize) private var controlSize
    @FocusState private var focused: Bool

    var body: some View {
        let metrics = ControlMetrics(controlSize)
        content
            .focused($focused)
            .font(.system(size: metrics.font))
            .foregroundStyle(Theme.text, Theme.textSubtle)
            .padding(.horizontal, 10)
            .padding(.vertical, 4)
            .frame(minHeight: metrics.height)
            .fieldBox(focused: focused, radius: metrics.radius)
    }
}

extension View {
    /// Outlined field background for custom inputs (search bars, text editors).
    func fieldBox(focused: Bool = false, radius: CGFloat = Theme.Radius.md) -> some View {
        modifier(FieldBox(focused: focused, radius: radius))
    }
}

private struct FieldBox: ViewModifier {
    let focused: Bool
    let radius: CGFloat

    @Environment(\.controlPreview) private var preview
    @Environment(\.isEnabled) private var isEnabled

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius)
        let ringed = focused || preview == .focused
        content
            .background(Theme.surface, in: shape)
            .overlay {
                shape.strokeBorder(ringed ? Theme.accent.opacity(0.65) : Theme.borderStrong, lineWidth: ringed ? 1.5 : 1)
            }
            .opacity(isEnabled ? 1 : 0.6)
    }
}

extension TextFieldStyle where Self == FieldStyle {
    static var field: FieldStyle { FieldStyle() }
}
