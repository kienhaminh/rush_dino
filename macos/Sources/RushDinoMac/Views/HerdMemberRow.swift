import RushDinoCore
import SwiftUI

struct DinoAvatar: View {
    var size: CGFloat = 44

    var body: some View {
        Image(nsImage: MenuBarIcon.image)
            .resizable()
            .scaledToFit()
            .foregroundStyle(Theme.accentText)
            .padding(size * 0.18)
            .frame(width: size, height: size)
            .background(Theme.accentSurface, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
            .accessibilityHidden(true)
    }
}

struct HerdMemberRow: View {
    let agent: AgentSummary
    let resuming: Bool
    let open: () -> Void
    let resume: () -> Void
    @State private var hovering = false

    var body: some View {
        HStack(spacing: 16) {
            Button(action: open) {
                HStack(spacing: 16) {
                    DinoAvatar()
                    VStack(alignment: .leading, spacing: 5) {
                        Text(agent.name)
                            .font(.system(size: Theme.body, weight: .semibold))
                            .foregroundStyle(Theme.text)
                            .lineLimit(1)
                        Text(agent.description.isEmpty ? "No description yet" : agent.description)
                            .font(.system(size: Theme.secondary))
                            .foregroundStyle(Theme.textMuted)
                            .lineLimit(2)
                            .multilineTextAlignment(.leading)
                        HerdMemberStatus(paused: agent.health.autoPaused)
                        if let project = agent.projectName {
                            Text("\(agent.teamRole == "pm" ? "PM" : "Specialist") · \(project)")
                                .font(.system(size: Theme.micro))
                                .foregroundStyle(Theme.accentText)
                                .lineLimit(1)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    Image(systemName: "chevron.right")
                        .font(.system(size: Theme.micro, weight: .semibold))
                        .foregroundStyle(Theme.textMuted)
                        .accessibilityHidden(true)
                }
                .font(.system(size: Theme.micro))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Open \(agent.name)")
            if agent.health.autoPaused {
                Button("Resume", action: resume)
                    .controlSize(.small)
                    .disabled(resuming)
                    .help("Auto-paused after \(agent.health.consecutiveFailures) failures")
            }
        }
        .padding(16)
        .background(hovering ? Theme.fill : .clear, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
        .onHover { hovering = $0 }
    }
}

struct HerdMemberStatus: View {
    let paused: Bool

    var body: some View {
        Label(paused ? "Paused" : "Available", systemImage: paused ? "pause.circle" : "circle")
            .font(.system(size: Theme.micro))
            .foregroundStyle(paused ? Theme.danger : Theme.textMuted)
    }
}
