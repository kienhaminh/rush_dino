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
            .frame(height: RootView.headerHeight)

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
                            VStack(alignment: .leading, spacing: 6) {
                                Text("From \(store.decisionSource(request.conversationId))")
                                    .font(.system(size: Theme.micro, weight: .medium))
                                    .foregroundStyle(Theme.textMuted)
                                    .padding(.leading, 4)
                                InputRequestCard(request: request) { values in
                                    store.resolveInputRequest(request.requestId, values: values)
                                }
                            }
                        }
                    }
                    .padding(14)
                }
                .clipped()
            }
        }
    }
}

/// Header button for the Decisions panel; shows the pending count.
struct DecisionsToggle: View {
    @Bindable var store: AppStore

    var body: some View {
        Button {
            if store.showsChat {
                store.decisionsVisible.toggle()
            } else {
                store.openMainChat()
                store.decisionsVisible = true
            }
        } label: {
            Image(systemName: "sidebar.right")
                .font(.system(size: 14))
                .frame(width: 28, height: 28)
                .overlay(alignment: .topTrailing) {
                    if store.decisionCount > 0 {
                        Text("\(store.decisionCount)")
                            .font(.system(size: 9.5, weight: .bold))
                            .foregroundStyle(Theme.attention)
                            .frame(minWidth: 14, minHeight: 14)
                            .background(Theme.attentionSurface, in: Capsule())
                            .offset(x: 1, y: -1)
                    }
                }
        }
        .buttonStyle(.icon)
        .foregroundStyle(store.showsChat && store.decisionsVisible ? Theme.text : Theme.icon)
        .help("Toggle Decisions (⌥⌘0)")
        .accessibilityLabel("Decisions")
        .accessibilityValue(store.decisionCount > 0 ? "\(store.decisionCount) waiting" : "None waiting")
    }
}
