import RushDinoCore
import SwiftUI

struct HerdMemberCard: View {
    let agent: AgentSummary
    let resuming: Bool
    let open: () -> Void
    let resume: () -> Void
    @State private var hovering = false

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Button(action: open) {
                VStack(alignment: .leading, spacing: 12) {
                    HStack {
                        DinoAvatar(size: 52)
                        Spacer()
                        Image(systemName: "chevron.right")
                            .font(.system(size: Theme.micro, weight: .semibold))
                            .foregroundStyle(Theme.textMuted)
                            .accessibilityHidden(true)
                    }
                    VStack(alignment: .leading, spacing: 6) {
                        Text(agent.name)
                            .font(.system(size: Theme.body, weight: .semibold))
                            .foregroundStyle(Theme.text)
                            .lineLimit(1)
                        Text(agent.description.isEmpty ? "No description yet" : agent.description)
                            .font(.system(size: Theme.secondary))
                            .foregroundStyle(Theme.textMuted)
                            .lineLimit(2)
                            .frame(height: 36, alignment: .topLeading)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    if let project = agent.projectName {
                        Text("\(agent.teamRole == "pm" ? "PM" : "Specialist") · \(project)")
                            .font(.system(size: Theme.micro))
                            .foregroundStyle(Theme.accentText)
                            .lineLimit(1)
                    }
                }
                .multilineTextAlignment(.leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Open \(agent.name)")
            HStack {
                HerdMemberStatus(paused: agent.health.autoPaused)
                Spacer()
                if agent.health.autoPaused {
                    Button("Resume", action: resume)
                        .controlSize(.small)
                        .disabled(resuming)
                        .help("Auto-paused after \(agent.health.consecutiveFailures) failures")
                }
            }
            .frame(height: 24)
        }
        .padding(16)
        .background(hovering ? Theme.fill : Theme.surface, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
        .overlay { RoundedRectangle(cornerRadius: Theme.Radius.lg).strokeBorder(Theme.border) }
        .onHover { hovering = $0 }
    }
}
