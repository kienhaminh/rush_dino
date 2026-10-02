import RushDinoCore
import SwiftUI

/// Right-hand panel listing everything waiting on the operator: tool
/// approvals from every conversation and this chat's input requests.
struct DecisionsPanel: View {
    @Bindable var store: AppStore

    var body: some View {
        PagePanel {
            HStack(spacing: 8) {
                Text("Decisions").font(.system(size: 13, weight: .semibold))
                if store.decisionCount > 0 {
                    Text("\(store.decisionCount)")
                        .font(.system(size: Theme.micro, weight: .semibold, design: .monospaced))
                        .foregroundStyle(Theme.textSubtle)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 1)
                        .background(Theme.fill, in: Capsule())
                }
                Spacer()
            }
            .padding(.horizontal, 18)
            .frame(height: RootView.titleBarHeight)
            .background(Theme.canvas)

        } content: {
            if store.decisionCount == 0 {
                VStack(spacing: 8) {
                    AppIcon(.checkCircle, size: 22)
                        .foregroundStyle(Theme.success)
                    Text("Nothing needs your decision")
                        .font(.system(size: Theme.secondary, weight: .medium))
                    Text("Command and tool approvals and questions from the agent show up here.")
                        .font(.system(size: Theme.micro))
                        .foregroundStyle(Theme.textMuted)
                        .multilineTextAlignment(.center)
                }
                .padding(24)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 10) {
                        ForEach(store.commandApprovals) { approval in
                            CommandApprovalCard(
                                approval: approval,
                                source: store.decisionSource(approval.conversationId)
                            ) { approved in
                                store.decide(approval, approved: approved)
                            }
                        }
                        ForEach(store.decisionApprovals) { approval in
                            ApprovalCard(
                                tool: approval.tool,
                                arguments: approval.arguments,
                                source: store.decisionSource(approval.conversationId)
                            ) { approved in
                                store.decide(approval, approved: approved)
                            }
                        }
                        ForEach(store.decisionInputRequests) { request in
                            InputRequestCard(
                                request: request,
                                source: store.decisionSource(request.conversationId)
                            ) { values in
                                store.resolveInputRequest(request.requestId, values: values)
                            }
                        }
                    }
                    .padding(.horizontal, 14)
                    .padding(.bottom, 16)
                    .padding(.top, 4)
                }
            }
        }
        .background(Theme.canvas)
    }
}
