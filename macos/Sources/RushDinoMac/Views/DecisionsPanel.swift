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
                Text("\(store.decisionCount)")
                    .font(.system(size: 11.5, weight: .medium))
                    .monospacedDigit()
                    .foregroundStyle(Theme.textMuted)
                    .padding(.horizontal, 8)
                    .frame(height: 20)
                    .background(Theme.fill, in: Capsule())
                Spacer()
            }
            .padding(.horizontal, 18)
            .frame(height: RootView.headerHeight)

            if store.decisionCount == 0 {
                VStack(spacing: 8) {
                    Image(systemName: "checkmark.circle")
                        .font(.system(size: 22))
                        .foregroundStyle(Theme.icon)
                    Text("Nothing needs your decision")
                        .font(.system(size: Theme.secondary, weight: .semibold))
                    Text("Command and tool approvals and questions from the agent show up here.")
                        .font(.system(size: 12.5))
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
                            InputRequestCard(request: request) { values in
                                store.resolveInputRequest(request.requestId, values: values)
                            }
                        }
                    }
                    .padding(.horizontal, 14)
                    .padding(.top, 4)
                    .padding(.bottom, 16)
                }
                .scrollIndicators(.never)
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
                            .offset(x: 1)
                    }
                }
        }
        .buttonStyle(.icon)
        .foregroundStyle(store.showsChat && store.decisionsVisible ? Theme.text : Theme.icon)
        .frame(width: RootView.headerHeight, height: RootView.headerHeight)
        .help("Toggle Decisions (⌥⌘0)")
        .accessibilityLabel("Decisions")
        .accessibilityValue(store.decisionCount > 0 ? "\(store.decisionCount) waiting" : "None waiting")
    }
}
