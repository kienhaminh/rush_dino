import RushDinoCore
import SwiftUI

struct HerdMemberCard: View {
    let agent: AgentSummary
    let resuming: Bool
    let open: () -> Void
    let resume: () -> Void
    @State private var hovering = false

    private var isPM: Bool { agent.teamRole == "pm" }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Button(action: open) {
                VStack(alignment: .leading, spacing: 14) {
                    HStack(alignment: .center, spacing: 12) {
                        AgentAvatar(id: agent.id, size: 44, mascot: isPM)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(isPM ? "PM" : agent.name)
                                .font(.system(size: 14, weight: .semibold))
                                .foregroundStyle(Theme.text)
                                .lineLimit(1)
                            if isPM {
                                Text("Project Manager")
                                    .font(.system(size: 12.5))
                                    .foregroundStyle(Theme.textSubtle)
                                    .lineLimit(1)
                            }
                        }
                        Spacer(minLength: 8)
                        HerdMemberStatus(paused: agent.health.autoPaused)
                            .frame(maxHeight: .infinity, alignment: .top)
                            .padding(.top, 2)
                    }
                    VStack(alignment: .leading, spacing: 4) {
                        Text(agent.description.isEmpty ? "No description yet" : agent.description)
                            .font(.system(size: Theme.secondary))
                            .lineSpacing(3)
                            .foregroundStyle(Theme.textMuted)
                            .lineLimit(2, reservesSpace: true)
                        if let projects = agent.projectAssignmentSummary {
                            Text(projects)
                                .font(.system(size: Theme.micro))
                                .foregroundStyle(Theme.textSubtle)
                                .lineLimit(2)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .topLeading)
                }
                .multilineTextAlignment(.leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Open \(agent.name)")
            HStack(spacing: 6) {
                HerdMemberTags(agent: agent)
                Spacer(minLength: 8)
                if agent.health.autoPaused {
                    Button("Resume", action: resume)
                        .controlSize(.small)
                        .disabled(resuming)
                        .help("Auto-paused after \(agent.health.consecutiveFailures) failures")
                }
            }
            .frame(minHeight: 24)
        }
        .padding(18)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
        .overlay {
            RoundedRectangle(cornerRadius: Theme.Radius.lg)
                .strokeBorder(hovering ? Theme.borderStrong : Theme.border)
        }
        .shadow(color: .black.opacity(hovering ? 0.05 : 0), radius: 7, y: 4)
        .onHover { hovering = $0 }
    }
}

/// Footer tags of a member: PM and its project count, or the tool count.
struct HerdMemberTags: View {
    let agent: AgentSummary

    var body: some View {
        if agent.teamRole == "pm" {
            HerdTag(text: "PM", emphasized: true)
            if !agent.projectAssignments.isEmpty {
                let count = agent.projectAssignments.count
                HerdTag(text: "\(count) \(count == 1 ? "Project" : "Projects")", symbol: "folder")
            }
        } else {
            let count = commaList(agent.tools).count
            HerdTag(text: "\(count) \(count == 1 ? "tool" : "tools")")
        }
    }
}

struct HerdTag: View {
    let text: String
    var symbol: String?
    var emphasized = false

    var body: some View {
        HStack(spacing: 4) {
            if let symbol {
                Image(systemName: symbol).font(.system(size: 10))
            }
            Text(text).lineLimit(1)
        }
        .font(.system(size: 11.5, weight: emphasized ? .semibold : .regular))
        .foregroundStyle(emphasized ? Theme.text : Theme.textMuted)
        .padding(.horizontal, 8)
        .frame(height: 20)
        .background(emphasized ? Theme.selection : Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.sm))
    }
}
