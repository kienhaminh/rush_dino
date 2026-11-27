import SwiftUI

/// Page title with the one-line summary of what the section holds.
struct SettingsPageHeader: View {
    let section: SettingsSection

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(section.title)
                .font(.ui(Theme.title, .semibold))
                .accessibilityAddTraits(.isHeader)
            Text(section.summary)
                .font(.ui(Theme.secondary))
                .foregroundStyle(Theme.textSubtle)
        }
    }
}

/// A grouped list: optional label outside, rows inside one `item` card with no dividers, then a footnote.
struct SettingsGroup<Content: View>: View {
    var title: String?
    var badge: String?
    var loading = false
    var empty = false
    var emptyText = ""
    var footer: String?
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if title != nil || badge != nil {
                HStack(spacing: 8) {
                    if let title {
                        Text(title)
                            .font(.ui(Theme.secondary))
                            .foregroundStyle(Theme.textSubtle)
                            .accessibilityAddTraits(.isHeader)
                    }
                    if let badge { SettingsPill(text: badge) }
                    Spacer(minLength: 0)
                }
                .frame(minHeight: 24)
                .padding(.bottom, 4)
            }
            if loading {
                ProgressView().controlSize(.small).padding(.vertical, 16)
            } else if empty {
                Text(emptyText)
                    .font(.ui(Theme.secondary))
                    .foregroundStyle(Theme.textSubtle)
                    .padding(.vertical, 16)
            } else {
                VStack(alignment: .leading, spacing: 0) {
                    content
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 6)
                .background(Theme.item, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
            }
            if let footer {
                Text(footer)
                    .font(.ui(12))
                    .foregroundStyle(Theme.textSubtle)
                    .padding(.top, 12)
            }
        }
    }
}

/// Label on the left with an optional status line and detail under it, controls on the right.
struct SettingsRow<Trailing: View>: View {
    let label: String
    var detail: String?
    var detailColor: Color = Theme.textSubtle
    var status: StatusLine?
    @ViewBuilder let trailing: Trailing

    var body: some View {
        HStack(alignment: .center, spacing: 16) {
            VStack(alignment: .leading, spacing: 0) {
                Text(label).font(.ui(Theme.secondary, .medium))
                if let status { status.padding(.top, 3) }
                if let detail, !detail.isEmpty {
                    Text(detail)
                        .font(.ui(12))
                        .lineSpacing(2)
                        .foregroundStyle(detailColor)
                        .frame(maxWidth: 470, alignment: .leading)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.top, 6)
                }
            }
            Spacer(minLength: 12)
            HStack(spacing: 6) { trailing }
        }
        .padding(.vertical, 12)
        .frame(minHeight: 56)
    }
}

extension SettingsRow where Trailing == AnyView {
    init(label: String, value: String) {
        self.init(label: label) {
            AnyView(
                Text(value)
                    .font(.ui(12.5))
                    .foregroundStyle(Theme.textMuted)
                    .multilineTextAlignment(.trailing)
                    .textSelection(.enabled)
            )
        }
    }
}

/// Dot, state and optional detail: "● Configured · Default model …".
struct StatusLine: View {
    enum Dot { case ok, idle, attention, bad, live }

    let dot: Dot
    let text: String
    var detail: String?
    var monoDetail = false

    var body: some View {
        HStack(spacing: 7) {
            mark
            Text(text)
            if let detail {
                Text("·").opacity(0.55)
                Text(detail).font(monoDetail ? .mono(12) : nil)
            }
        }
        .font(.ui(12.5))
        .foregroundStyle(Theme.textSubtle)
        .lineLimit(1)
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private var mark: some View {
        switch dot {
        case .idle:
            Circle().strokeBorder(Theme.textSubtle, lineWidth: 1.25).frame(width: 6, height: 6)
        case .ok:
            Circle().fill(Tone.success.mark).frame(width: 6, height: 6)
        case .attention:
            Circle().fill(Tone.attention.mark).frame(width: 6, height: 6)
        case .bad:
            Circle().fill(Theme.danger).frame(width: 6, height: 6)
        case .live:
            Circle().fill(Theme.accent).frame(width: 6, height: 6)
        }
    }
}

/// Status shown beside controls: a coloured dot and a word.
struct StatusText: View {
    let text: String
    let color: Color

    var body: some View {
        HStack(spacing: 7) {
            Circle().fill(color).frame(width: 6, height: 6)
            Text(text).font(.ui(12.5)).foregroundStyle(Theme.textMuted)
        }
        .padding(.trailing, 4)
    }
}

struct SettingsPill: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.ui(11.5, .medium))
            .foregroundStyle(Theme.textMuted)
            .padding(.horizontal, 8)
            .frame(height: 20)
            .background(Theme.fill, in: RoundedRectangle(cornerRadius: 5))
    }
}

/// Chip for an origin, host or path; `mono` for code-like values.
struct SettingsChip: View {
    let text: String
    var mono = true

    var body: some View {
        Text(text)
            .font(mono ? .mono(11.5) : .ui(11.5))
            .foregroundStyle(Theme.textMuted)
            .padding(.horizontal, 8)
            .frame(height: 20)
            .background(Theme.fill, in: Capsule())
            .textSelection(.enabled)
    }
}

/// Buttons on a settings row: a tinted primary, a soft secondary, and a quiet link.
struct SettingsButtonStyle: ButtonStyle {
    enum Kind { case tint, soft, link, destructiveLink }

    let kind: Kind

    func makeBody(configuration: Configuration) -> some View {
        SettingsButton(configuration: configuration, kind: kind)
    }
}

private struct SettingsButton: View {
    let configuration: ButtonStyleConfiguration
    let kind: SettingsButtonStyle.Kind

    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.isFocused) private var isFocused
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var hovering = false

    var body: some View {
        configuration.label
            .font(.ui(Theme.secondary, .medium))
            .lineLimit(1)
            .foregroundStyle(labelColor)
            .padding(.horizontal, kind == .link || kind == .destructiveLink ? 8 : 12)
            .frame(height: 28)
            .background(face, in: RoundedRectangle(cornerRadius: Theme.Radius.sm))
            .overlay {
                if kind == .tint || kind == .soft {
                    RoundedRectangle(cornerRadius: Theme.Radius.sm).strokeBorder(Theme.hair2)
                }
            }
            .focusRing(isFocused, radius: Theme.Radius.sm)
            .contentShape(RoundedRectangle(cornerRadius: Theme.Radius.sm))
            .opacity(isEnabled ? 1 : 0.45)
            .onHover { hovering = $0 }
            .animation(controlMotion(reduceMotion), value: hovering)
    }

    private var labelColor: Color {
        switch kind {
        case .tint: Theme.text
        case .soft: Theme.text
        case .link: Theme.accentText
        case .destructiveLink: Theme.danger
        }
    }

    private var face: Color {
        switch kind {
        case .tint, .soft: configuration.isPressed ? Theme.press : hovering ? Theme.hover : Theme.surface
        case .link: hovering || configuration.isPressed ? Theme.accentSurface : .clear
        case .destructiveLink: configuration.isPressed ? Theme.danger.opacity(0.16) : hovering ? Theme.dangerSurface : .clear
        }
    }
}

extension ButtonStyle where Self == SettingsButtonStyle {
    static func settings(_ kind: SettingsButtonStyle.Kind) -> SettingsButtonStyle { SettingsButtonStyle(kind: kind) }
}
