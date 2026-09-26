import RushDinoCore
import SwiftUI

/// Pending tool approval in the Decisions panel: the loudest surface in the
/// app by design — the one place where the agent asks the operator to trust it.
struct ApprovalCard: View {
    let tool: String
    let arguments: JSONValue
    /// Conversation or channel the request came from.
    let source: String
    let decide: (Bool) -> Void

    var body: some View {
        HStack(spacing: 0) {
            Rectangle().fill(Theme.amber).frame(width: 3)
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Eyebrow(text: "Tool request", color: Theme.amber)
                    Spacer()
                    Meta(text: source).lineLimit(1)
                }
                Text(tool)
                    .font(.system(size: 14, weight: .semibold, design: .monospaced))
                    .lineLimit(1)
                ScrollView {
                    Text(arguments.pretty)
                        .font(.system(size: Theme.micro, design: .monospaced))
                        .foregroundStyle(Theme.ash)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(maxHeight: 120)
                .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 8) {
                    Spacer()
                    Button("Deny", role: .destructive) { decide(false) }
                    Button("Approve") { decide(true) }
                        .buttonStyle(.borderedProminent)
                }
                .controlSize(.small)
                .padding(.top, 4)
            }
            .padding(14)
        }
        .fixedSize(horizontal: false, vertical: true)
        .card(fill: Theme.gateSurface)
        .clipShape(RoundedRectangle(cornerRadius: 6))
    }
}
