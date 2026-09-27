import RushDinoCore
import SwiftUI

/// Right-hand panel listing everything waiting on the operator: tool
/// approvals from every conversation and this chat's input requests.
struct DecisionsPanel: View {
    @Bindable var store: AppStore

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Text("Decisions").font(.system(size: 13, weight: .semibold))
                if store.decisionCount > 0 {
                    Text("\(store.decisionCount)")
                        .font(.system(size: Theme.micro, weight: .semibold, design: .monospaced))
                        .foregroundStyle(Theme.onAttention)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 1)
                        .background(Theme.attention, in: Capsule())
                }
                Spacer()
            }
            .padding(.horizontal, 16)
            .frame(height: RootView.titleBarHeight)
            .background(Theme.surface)
            .overlay(alignment: .bottom) { Rectangle().fill(Theme.border).frame(height: 1) }

            if store.decisionCount == 0 {
                VStack(spacing: 8) {
                    Image(systemName: "checkmark.seal")
                        .font(.system(size: 22))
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
                    VStack(alignment: .leading, spacing: 12) {
                        ForEach(store.commandApprovals) { approval in
                            CommandApprovalCard(
                                approval: approval,
                                source: store.decisionSource(approval.conversationId)
                            ) { approved in
                                store.decide(approval, approved: approved)
                            }
                            .environment(\.accentYielded, approval.id != leadID)
                        }
                        ForEach(store.decisionApprovals) { approval in
                            ApprovalCard(
                                tool: approval.tool,
                                arguments: approval.arguments,
                                source: store.decisionSource(approval.conversationId)
                            ) { approved in
                                store.decide(approval, approved: approved)
                            }
                            .environment(\.accentYielded, approval.id != leadID)
                        }
                        ForEach(store.decisionInputRequests) { request in
                            VStack(alignment: .leading, spacing: 6) {
                                Text("From \(store.decisionSource(request.conversationId))")
                                    .font(.system(size: Theme.micro, weight: .medium))
                                    .foregroundStyle(Theme.textMuted)
                                    .padding(.leading, 4)
                                InputRequestCard(request: request) { values in
                                    store.resolveInputRequest(request.requestId, values: values)
                                }
                            }
                            .environment(\.accentYielded, request.id != leadID)
                        }
                    }
                    .padding(14)
                }
                .clipped()
            }
        }
        .background(Theme.surface)
    }

    /// The first card holds the panel's one accent; every later card yields it.
    private var leadID: String? {
        store.commandApprovals.first?.id ?? store.decisionApprovals.first?.id ?? store.decisionInputRequests.first?.id
    }
}

/// Title-bar toggle for the Decisions panel; shows the pending count.
struct DecisionsToggle: View {
    @Bindable var store: AppStore

    var body: some View {
        Button {
            store.decisionsVisible.toggle()
        } label: {
            Image(systemName: "sidebar.right")
                .font(.system(size: 14))
                .foregroundStyle(store.decisionCount > 0 ? Theme.attention : Theme.textMuted)
        }
        .buttonStyle(.icon)
        .help("Toggle Decisions (⌥⌘0)")
    }
}
