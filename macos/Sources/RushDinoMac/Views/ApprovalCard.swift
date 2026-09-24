import RushDinoCore
import SwiftUI

/// Pending tool approval: the loudest surface in the app by design — the one
/// place where the agent asks the operator to trust it.
struct ApprovalCard: View {
    let approval: PendingApproval
    let decide: (Bool) -> Void

    var body: some View {
        HStack(spacing: 0) {
            Rectangle().fill(Theme.amber).frame(width: 3)
            VStack(alignment: .leading, spacing: 8) {
                Eyebrow(text: "Tool request", color: Theme.amber)
                Text(approval.tool)
                    .font(.system(size: 14, weight: .semibold, design: .monospaced))
                ScrollView {
                    Text(approval.arguments.pretty)
                        .font(.system(size: Theme.micro, design: .monospaced))
                        .foregroundStyle(Theme.ash)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(maxHeight: 160)
                .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 8) {
                    Spacer()
                    Button("Deny", role: .destructive) { decide(false) }
                    Button("Approve") { decide(true) }
                        .buttonStyle(.borderedProminent)
                }
                .padding(.top, 4)
            }
            .padding(16)
        }
        .fixedSize(horizontal: false, vertical: true)
        .card(fill: Theme.gateSurface)
        .clipShape(RoundedRectangle(cornerRadius: 6))
        .frame(maxWidth: 672, alignment: .leading)
    }
}
