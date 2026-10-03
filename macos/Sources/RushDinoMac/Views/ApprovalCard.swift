import RushDinoCore
import SwiftUI

/// A request on the Decisions panel: a grey card with a titled header and the actions at the foot.
struct DecisionCard<Content: View>: View {
    let symbol: String
    let title: String
    /// Conversation or channel the request came from.
    var source: String?
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Image(systemName: symbol)
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.attentionFill)
                Text(title)
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(Theme.textMuted)
                Spacer(minLength: 8)
                if let source {
                    Text(source)
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.textSubtle)
                        .lineLimit(1)
                }
            }
            content
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(title)
    }
}

/// Monospaced excerpt on a surface; keys read in the link colour.
struct DecisionCode: View {
    let text: String
    var expanded = false

    var body: some View {
        ScrollView(.vertical) {
            Text(text)
                .font(.system(size: 11.5, design: .monospaced))
                .foregroundStyle(Theme.textMuted)
                .textSelection(.enabled)
                .lineSpacing(2)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .scrollDisabled(!expanded)
        .frame(maxHeight: expanded ? 180 : 56)
        .fixedSize(horizontal: false, vertical: true)
        .padding(.horizontal, 11)
        .padding(.vertical, 9)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
        .overlay(RoundedRectangle(cornerRadius: Theme.Radius.md).strokeBorder(Theme.border))
        .padding(.top, 10)
        .padding(.bottom, 8)
    }
}

struct DecisionDisclosure: View {
    @Binding var expanded: Bool

    var body: some View {
        Button {
            withAnimation(.easeOut(duration: 0.15)) { expanded.toggle() }
        } label: {
            HStack(spacing: 6) {
                Image(systemName: "chevron.down")
                    .font(.system(size: 9, weight: .semibold))
                    .rotationEffect(.degrees(expanded ? 180 : 0))
                Text(expanded ? "Hide details" : "Show details")
            }
            .font(.system(size: 12))
            .foregroundStyle(Theme.textSubtle)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

struct DecisionActions<Leading: View>: View {
    @ViewBuilder let leading: Leading

    var body: some View {
        HStack(spacing: 6) {
            Spacer(minLength: 0)
            leading
        }
        .controlSize(.small)
        .padding(.top, 12)
    }
}

/// Pending tool approval in the Decisions panel: the one place where the agent asks the operator
/// to trust it.
struct ApprovalCard: View {
    let tool: String
    let arguments: JSONValue
    let source: String
    let decide: (Bool) -> Void

    @State private var expanded = false

    var body: some View {
        DecisionCard(symbol: "hand.raised", title: "Tool request", source: source) {
            Text(tool)
                .font(.system(size: 13.5, weight: .semibold, design: .monospaced))
                .lineLimit(1)
                .padding(.top, 10)
            DecisionCode(text: arguments.pretty, expanded: expanded)
            DecisionDisclosure(expanded: $expanded)
            DecisionActions {
                Button("Deny", role: .destructive) { decide(false) }
                    .buttonStyle(.ghost)
                Button("Approve") { decide(true) }
                    .buttonStyle(.primary)
            }
        }
    }
}
