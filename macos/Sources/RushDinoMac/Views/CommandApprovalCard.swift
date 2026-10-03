import RushDinoCore
import SwiftUI

/// A durable command approval: what would run, where, with which effects,
/// and until when the operator can decide.
struct CommandApprovalCard: View {
    let approval: CommandApproval
    let source: String
    let decide: (Bool) -> Void

    @State private var expanded = false

    private var details: [String] { approval.effectLabels + approval.resourceLines }

    var body: some View {
        DecisionCard(
            symbol: "hand.raised",
            title: approval.kind == "scope" ? "Scope request" : "Command request",
            source: source
        ) {
            Text(approval.title)
                .font(.system(size: 13.5, weight: .semibold, design: .monospaced))
                .lineLimit(1)
                .padding(.top, 10)
            if let command = approval.commandLine {
                DecisionCode(text: command, expanded: expanded)
            }
            if let reason = approval.reason {
                Text(reason)
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.textMuted)
                    .padding(.bottom, 8)
            }
            if expanded {
                VStack(alignment: .leading, spacing: 3) {
                    ForEach(details, id: \.self) { line in
                        Label(line, systemImage: "arrow.turn.down.right")
                            .font(.system(size: 11.5))
                            .foregroundStyle(Theme.textMuted)
                            .lineLimit(2)
                    }
                    if let expires = approval.expiresAt {
                        Text("Expires \(Text(expires, style: .relative))")
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundStyle(Theme.attention)
                    }
                }
                .padding(.bottom, 8)
            }
            if !details.isEmpty || approval.expiresAt != nil {
                DecisionDisclosure(expanded: $expanded)
            }
            DecisionActions {
                Button("Deny", role: .destructive) { decide(false) }
                    .buttonStyle(.ghost)
                Button("Approve") { decide(true) }
                    .buttonStyle(.primary)
            }
        }
    }
}
