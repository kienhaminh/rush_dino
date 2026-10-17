import SwiftUI

/// Page title with the one-line summary of what the section holds, and an optional action beside the title.
struct SettingsPageHeader: View {
    let section: SettingsSection
    var action: GroupAction?

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 16) {
                Text(section.title)
                    .font(.system(size: Theme.title, weight: .semibold))
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                if let action {
                    Button(action: action.perform) {
                        Label(action.title, systemImage: action.symbol)
                            .labelStyle(.titleAndIcon)
                    }
                    .buttonStyle(.settings(.link))
                    .padding(.trailing, -8)
                }
            }
            Text(section.summary)
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textSubtle)
        }
    }
}

/// Header button on a settings page.
struct GroupAction {
    let title: String
    let symbol: String
    let perform: () -> Void
}

/// A run of rows under an optional heading, separated by hairlines and a footnote.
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
                            .font(.system(size: Theme.secondary, weight: .semibold))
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
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textSubtle)
                    .padding(.vertical, 16)
            } else {
                Group(subviews: content) { rows in
                    ForEach(Array(rows.enumerated()), id: \.offset) { index, row in
                        if index > 0 {
                            Rectangle().fill(Theme.border).frame(height: 1)
                        }
                        row
                    }
                }
            }
            if let footer {
                Text(footer)
                    .font(.system(size: 12))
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
    var below: AnyView?
    @ViewBuilder let trailing: Trailing

    /// Puts `view` under the row's text, for a field that needs the full width.
    func below(_ view: some View) -> Self {
        var copy = self
        copy.below = AnyView(view)
        return copy
    }

    var body: some View {
        HStack(alignment: below == nil ? .center : .top, spacing: 16) {
            VStack(alignment: .leading, spacing: 0) {
                Text(label).font(.system(size: Theme.secondary, weight: .medium))
                if let status { status.padding(.top, 3) }
                if let detail, !detail.isEmpty {
                    Text(detail)
                        .font(.system(size: 12))
                        .lineSpacing(2)
                        .foregroundStyle(detailColor)
                        .frame(maxWidth: 470, alignment: .leading)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.top, 6)
                }
                if let below { below.padding(.top, 10) }
            }
            Spacer(minLength: 12)
            HStack(spacing: 6) { trailing }
        }
        .padding(.vertical, 16)
        .frame(minHeight: 68)
    }
}

extension SettingsRow where Trailing == AnyView {
    init(label: String, value: String) {
        self.init(label: label) {
            AnyView(
                Text(value)
                    .font(.system(size: 12.5))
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
                Text(detail).font(monoDetail ? .system(size: 12, design: .monospaced) : nil)
            }
        }
        .font(.system(size: 12.5))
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
            Text(text).font(.system(size: 12.5)).foregroundStyle(Theme.textMuted)
        }
        .padding(.trailing, 4)
    }
}

struct SettingsPill: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: 11.5, weight: .medium))
            .foregroundStyle(Theme.textMuted)
            .padding(.horizontal, 8)
            .frame(height: 20)
            .background(Theme.fill, in: Capsule())
    }
}

/// Chip for an origin, host or path; `mono` for code-like values.
struct SettingsChip: View {
    let text: String
    var mono = true

    var body: some View {
        Text(text)
            .font(mono ? .system(size: 11.5, design: .monospaced) : .system(size: 11.5))
            .foregroundStyle(Theme.textMuted)
            .padding(.horizontal, 8)
            .frame(height: 20)
            .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.sm))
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
            .font(.system(size: Theme.secondary, weight: .medium))
            .lineLimit(1)
            .foregroundStyle(labelColor)
            .padding(.horizontal, kind == .link || kind == .destructiveLink ? 8 : 12)
            .frame(height: 28)
            .background(face, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
            .overlay {
                if kind == .tint || kind == .soft {
                    RoundedRectangle(cornerRadius: Theme.Radius.md).strokeBorder(Theme.borderStrong)
                }
            }
            .focusRing(isFocused, radius: Theme.Radius.md)
            .contentShape(RoundedRectangle(cornerRadius: Theme.Radius.md))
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
        case .tint, .soft: configuration.isPressed ? Theme.selection : hovering ? Theme.hover : .clear
        case .link: hovering || configuration.isPressed ? Theme.accentSurface : .clear
        case .destructiveLink: configuration.isPressed ? Theme.danger.opacity(0.16) : hovering ? Theme.dangerSurface : .clear
        }
    }
}

extension ButtonStyle where Self == SettingsButtonStyle {
    static func settings(_ kind: SettingsButtonStyle.Kind) -> SettingsButtonStyle { SettingsButtonStyle(kind: kind) }
}
