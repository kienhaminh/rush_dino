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
                        .foregroundStyle(Theme.ink)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 1)
                        .background(Theme.amber, in: Capsule())
                }
                Spacer()
            }
            .padding(.horizontal, 16)
            .frame(height: RootView.titleBarHeight)
            .background(Theme.panel)
            .overlay(alignment: .bottom) { Rectangle().fill(Theme.ridge).frame(height: 1) }

            if store.decisionCount == 0 {
                VStack(spacing: 8) {
                    Image(systemName: "checkmark.seal")
                        .font(.system(size: 22))
                        .foregroundStyle(Theme.moss)
                    Text("Nothing needs your decision")
                        .font(.system(size: Theme.secondary, weight: .medium))
                    Text("Command and tool approvals and questions from the agent show up here.")
                        .font(.system(size: Theme.micro))
                        .foregroundStyle(Theme.ash)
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
                        ForEach(store.pendingInputRequests) { request in
                            InputRequestCard(request: request) { values in
                                store.resolveInputRequest(request.requestId, values: values)
                            }
                        }
                    }
                    .padding(14)
                }
                .clipped()
            }
        }
        .background(Theme.panel)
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
                .foregroundStyle(store.decisionCount > 0 ? Theme.amber : Theme.ash)
        }
        .buttonStyle(.borderless)
        .help("Toggle Decisions (⌥⌘0)")
    }
}
