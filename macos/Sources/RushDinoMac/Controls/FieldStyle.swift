import SwiftUI

/// Text field on the canvas inside a hairline ring, ringed in accent with a soft halo while it has focus.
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
            .font(.ui(metrics.font))
            .foregroundStyle(Theme.text, Theme.textSubtle)
            .padding(.horizontal, 10)
            .padding(.vertical, 4)
            .frame(minHeight: metrics.height)
            .fieldBox(focused: focused)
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
    @State private var hovering = false

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius)
        let ringed = focused || preview == .focused
        content
            .background(Theme.canvas, in: shape)
            .overlay { shape.strokeBorder(ringed ? Theme.accent : hovering ? Theme.borderStrong : Theme.hair2) }
            .background {
                if ringed {
                    RoundedRectangle(cornerRadius: radius + 3).fill(Theme.accent.opacity(0.22)).padding(-3)
                }
            }
            .onHover { hovering = $0 }
            .opacity(isEnabled ? 1 : 0.6)
    }
}

extension TextFieldStyle where Self == FieldStyle {
    static var field: FieldStyle { FieldStyle() }
}
