import RushDinoCore
import SwiftUI

/// A durable command approval: what would run, where, with which effects,
/// and until when the operator can decide.
struct CommandApprovalCard: View {
    let approval: CommandApproval
    let source: String
    let decide: (Bool) -> Void

    var body: some View {
        HStack(spacing: 0) {
            Rectangle().fill(Theme.attentionFill).frame(width: 3)
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Eyebrow(text: approval.kind == "scope" ? "Scope request" : "Command request", color: Theme.attention)
                    Spacer()
                    Meta(text: source).lineLimit(1)
                }
                Text(approval.title)
                    .font(.system(size: 14, weight: .semibold, design: .monospaced))
                    .lineLimit(1)
                if let command = approval.commandLine {
                    Text(command)
                        .font(.system(size: Theme.micro, design: .monospaced))
                        .foregroundStyle(Theme.textMuted)
                        .textSelection(.enabled)
                        .lineLimit(4)
                }
                if let reason = approval.reason {
                    Text(reason).font(.system(size: Theme.secondary))
                }
                ForEach(approval.effectLabels + approval.resourceLines, id: \.self) { line in
                    Label(line, systemImage: "arrow.turn.down.right")
                        .font(.system(size: Theme.micro))
                        .foregroundStyle(Theme.textMuted)
                        .lineLimit(2)
                }
                if let expires = approval.expiresAt {
                    Text("Expires \(Text(expires, style: .relative))")
                        .font(.system(size: Theme.micro, weight: .medium))
                        .foregroundStyle(Theme.attention)
                }
                HStack(spacing: 8) {
                    Spacer()
                    Button("Deny", role: .destructive) { decide(false) }
                    Button("Approve") { decide(true) }
                        .buttonStyle(.primary)
                }
                .controlSize(.small)
                .padding(.top, 4)
            }
            .padding(14)
        }
        .fixedSize(horizontal: false, vertical: true)
        .card(fill: Theme.attentionSurface)
        .clipShape(RoundedRectangle(cornerRadius: 6))
    }
}
