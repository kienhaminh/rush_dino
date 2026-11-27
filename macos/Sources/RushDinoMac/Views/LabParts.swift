import SwiftUI

/// Grey-filled button for secondary actions inside a page ("Add model").
struct LabSoftButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        SoftBody(configuration: configuration)
    }

    private struct SoftBody: View {
        let configuration: ButtonStyleConfiguration
        @Environment(\.isEnabled) private var isEnabled
        @Environment(\.controlSize) private var controlSize
        @State private var hovering = false

        var body: some View {
            let metrics = ControlMetrics(controlSize)
            configuration.label
                .font(.ui(metrics.font, .medium))
                .foregroundStyle(Theme.text)
                .lineLimit(1)
                .padding(.horizontal, metrics.padding)
                .frame(height: metrics.height)
                .background(
                    configuration.isPressed || hovering ? Theme.selection : Theme.fill,
                    in: RoundedRectangle(cornerRadius: metrics.radius)
                )
                .opacity(isEnabled ? 1 : 0.45)
                .contentShape(Rectangle())
                .onHover { hovering = $0 }
        }
    }
}

extension ButtonStyle where Self == LabSoftButtonStyle {
    static var labSoft: LabSoftButtonStyle { LabSoftButtonStyle() }
}

/// Rounded status label: a green tint for a positive state, grey for everything else.
struct LabPill: View {
    let text: String
    var positive = false

    var body: some View {
        Text(text)
            .font(.ui(11.5, .medium))
            .foregroundStyle(positive ? Theme.success : Theme.textMuted)
            .padding(.horizontal, 8)
            .frame(height: 20)
            .background(positive ? Theme.successSurface : Theme.fill, in: RoundedRectangle(cornerRadius: 5))
    }
}

/// Page section title with an optional muted count or caption.
struct LabSectionHeading: View {
    let title: String
    var detail: String?
    var compact = false

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(title).font(.ui(12.5, .semibold))
            if let detail {
                Text(detail).font(.ui(11.5)).foregroundStyle(Theme.textSubtle)
            }
            Spacer(minLength: 8)
        }
        .padding(.top, compact ? 14 : 22)
        .padding(.bottom, 8)
        .accessibilityAddTraits(.isHeader)
    }
}

/// Centred empty state: icon, title, a line of explanation and an optional action.
struct LabEmptyState<Action: View>: View {
    let symbol: String
    let title: String
    let message: String
    @ViewBuilder var action: Action

    var body: some View {
        VStack(spacing: 8) {
            Image(systemName: symbol)
                .font(.ui(24, .light))
                .foregroundStyle(Theme.textSubtle)
            Text(title).font(.ui(14, .semibold))
            Text(message)
                .font(.ui(Theme.secondary))
                .foregroundStyle(Theme.textMuted)
                .multilineTextAlignment(.center)
            action.padding(.top, 6)
        }
        .frame(maxWidth: 380)
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

extension LabEmptyState where Action == EmptyView {
    init(symbol: String, title: String, message: String) {
        self.init(symbol: symbol, title: title, message: message) { EmptyView() }
    }
}
