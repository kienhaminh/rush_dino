import RushDinoCore
import SwiftUI

/// A request waiting in the chat: a grey card with a titled header and the actions at the foot.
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
