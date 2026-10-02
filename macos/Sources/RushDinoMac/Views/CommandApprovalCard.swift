import RushDinoCore
import SwiftUI

/// A durable command approval: what would run, where, with which effects,
/// and until when the operator can decide.
struct CommandApprovalCard: View {
    let approval: CommandApproval
    let source: String
    let decide: (Bool) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                AppIcon(.hand, size: 14).foregroundStyle(Theme.attentionFill)
                Text(approval.kind == "scope" ? "Scope request" : "Command request")
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(Theme.textMuted)
                Spacer(minLength: 8)
                Text(source)
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
                    .lineLimit(1)
            }
            Text(approval.title)
                .font(.system(size: 13.5, weight: .semibold))
                .lineLimit(1)
            if let command = approval.commandLine {
                Text(command)
                    .font(.system(size: Theme.micro, design: .monospaced))
                    .foregroundStyle(Theme.textMuted)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(10)
                    .background(Theme.surface, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Theme.border, lineWidth: 1))
            }
            if let reason = approval.reason {
                Text(reason)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
            }
            ForEach(approval.effectLabels + approval.resourceLines, id: \.self) { line in
                Label(line, icon: .arrowTurn)
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.textMuted)
                    .lineLimit(2)
            }
            if let expires = approval.expiresAt {
                Text("Expires \(Text(expires, style: .relative))")
                    .font(.system(size: Theme.micro, weight: .medium))
                    .foregroundStyle(Theme.attention)
            }
            HStack(spacing: 6) {
                Spacer()
                Button("Deny", role: .destructive) { decide(false) }
                    .buttonStyle(.ghost)
                Button("Approve") { decide(true) }
                    .buttonStyle(.primary)
            }
            .controlSize(.small)
            .padding(.top, 2)
        }
        .padding(14)
        .fixedSize(horizontal: false, vertical: true)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: 14))
    }
}
