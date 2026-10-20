import SwiftUI

/// Grey-filled button for secondary actions inside a page ("Add variant", "Blind judge").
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
                .font(.system(size: metrics.font, weight: .medium))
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

/// Borderless text action: accent text, or muted text that turns red on hover for destructive ones.
struct LabLinkButtonStyle: ButtonStyle {
    var destructive = false

    func makeBody(configuration: Configuration) -> some View {
        LinkBody(configuration: configuration, destructive: destructive)
    }

    private struct LinkBody: View {
        let configuration: ButtonStyleConfiguration
        let destructive: Bool
        @Environment(\.isEnabled) private var isEnabled
        @Environment(\.controlSize) private var controlSize
        @State private var hovering = false

        var body: some View {
            let metrics = ControlMetrics(controlSize)
            configuration.label
                .font(.system(size: metrics.font, weight: .medium))
                .foregroundStyle(color)
                .lineLimit(1)
                .padding(.horizontal, 8)
                .frame(height: metrics.height)
                .background(hovering ? (destructive ? Theme.dangerSurface : Theme.accentSurface) : .clear, in: RoundedRectangle(cornerRadius: metrics.radius))
                .opacity(isEnabled ? 1 : 0.45)
                .contentShape(Rectangle())
                .onHover { hovering = $0 }
        }

        private var color: Color {
            guard destructive else { return Theme.accentText }
            return hovering ? Theme.danger : Theme.textSubtle
        }
    }
}

extension ButtonStyle where Self == LabSoftButtonStyle {
    static var labSoft: LabSoftButtonStyle { LabSoftButtonStyle() }
}

extension ButtonStyle where Self == LabLinkButtonStyle {
    static var labLink: LabLinkButtonStyle { LabLinkButtonStyle() }
    static var labLinkDestructive: LabLinkButtonStyle { LabLinkButtonStyle(destructive: true) }
}

/// Pop-up choice on a grey face with a trailing chevron.
struct LabSelect<Content: View>: View {
    let title: String
    var maxWidth: CGFloat?
    @ViewBuilder let content: Content

    var body: some View {
        Menu {
            content
        } label: {
            HStack(spacing: 6) {
                Text(title).lineLimit(1).truncationMode(.tail)
                Spacer(minLength: 0)
                Image(systemName: "chevron.down")
                    .font(.system(size: 9, weight: .semibold))
                    .foregroundStyle(Theme.icon)
            }
            .font(.system(size: 12))
            .foregroundStyle(Theme.text)
            .padding(.horizontal, 10)
            .frame(height: 28)
            .frame(maxWidth: maxWidth)
            .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
            .contentShape(Rectangle())
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize(horizontal: maxWidth == nil, vertical: true)
    }
}

/// Small grey label such as "used" or "Live".
struct LabTag: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: 11.5))
            .foregroundStyle(Theme.textMuted)
            .padding(.horizontal, 8)
            .frame(height: 20)
    }
}

/// Rounded status label: a green tint for a winner, grey for everything else.
struct LabPill: View {
    let text: String
    var positive = false

    var body: some View {
        Text(text)
            .font(.system(size: 11.5, weight: .medium))
            .foregroundStyle(positive ? Theme.success : Theme.textMuted)
            .padding(.horizontal, 8)
            .frame(height: 20)
            .background(positive ? Theme.successFill.opacity(0.12) : Theme.fill, in: Capsule())
    }
}

/// Page section title with an optional muted count or caption.
struct LabSectionHeading: View {
    let title: String
    var detail: String?
    var compact = false

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(title).font(.system(size: 12.5, weight: .semibold))
            if let detail {
                Text(detail).font(.system(size: 11.5)).foregroundStyle(Theme.textSubtle)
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
                .font(.system(size: 24, weight: .light))
                .foregroundStyle(Theme.textSubtle)
            Text(title).font(.system(size: 14, weight: .semibold))
            Text(message)
                .font(.system(size: Theme.secondary))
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

/// Muted chevron toggle that reveals the content below it.
struct LabDisclosure: View {
    let title: String
    @Binding var isOpen: Bool

    var body: some View {
        Button {
            withAnimation(.easeOut(duration: 0.12)) { isOpen.toggle() }
        } label: {
            HStack(spacing: 5) {
                Image(systemName: "chevron.right")
                    .font(.system(size: 8.5, weight: .bold))
                    .rotationEffect(.degrees(isOpen ? 90 : 0))
                Text(title)
            }
            .font(.system(size: 11.5, weight: .medium))
            .foregroundStyle(Theme.textSubtle)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityValue(isOpen ? "Expanded" : "Collapsed")
    }
}

/// Icon-only overflow menu for secondary actions.
struct LabMoreMenu<Content: View>: View {
    var hint = "More actions"
    var symbol = "ellipsis"
    @ViewBuilder let content: Content

    var body: some View {
        Menu {
            content
        } label: {
            Image(systemName: symbol)
        }
        .menuStyle(.button)
        .buttonStyle(.icon)
        .menuIndicator(.hidden)
        .fixedSize()
        .hoverHint(hint)
        .accessibilityLabel(hint)
    }
}
