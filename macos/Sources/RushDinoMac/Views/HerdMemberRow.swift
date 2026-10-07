import RushDinoCore
import SwiftUI

/// The dino head on a rounded tile; `mascot` tints it with the accent, the rest sit on `fill`.
struct DinoAvatar: View {
    var size: CGFloat = 44
    var mascot = true

    var body: some View {
        Image(nsImage: MenuBarIcon.image)
            .resizable()
            .scaledToFit()
            .foregroundStyle(mascot ? Theme.accentText : Theme.textMuted)
            .padding(size * 0.2)
            .frame(width: size, height: size)
            .background(mascot ? Theme.accentSurface : Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
            .overlay {
                if !mascot { RoundedRectangle(cornerRadius: Theme.Radius.lg).strokeBorder(Theme.border) }
            }
            .accessibilityHidden(true)
    }
}

struct HerdMemberRow: View {
    let agent: AgentSummary
    let resuming: Bool
    let open: () -> Void
    let resume: () -> Void
    @State private var hovering = false

    private var isPM: Bool { agent.teamRole == "pm" }

    var body: some View {
        HStack(spacing: 14) {
            Button(action: open) {
                HStack(spacing: 14) {
                    AgentAvatar(id: agent.id, size: 36, mascot: isPM)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(isPM ? "PM" : agent.name)
                            .font(.system(size: 13.5, weight: .semibold))
                            .foregroundStyle(Theme.text)
                            .lineLimit(1)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(agent.description.isEmpty ? "No description yet" : agent.description)
                                .font(.system(size: 12.5))
                                .foregroundStyle(Theme.textMuted)
                                .lineLimit(1)
                            if let projects = agent.projectAssignmentSummary {
                                Text(projects)
                                    .font(.system(size: 11.5))
                                    .foregroundStyle(Theme.textSubtle)
                                    .lineLimit(1)
                            }
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    HStack(spacing: 6) { HerdMemberTags(agent: agent) }
                    HerdMemberStatus(paused: agent.health.autoPaused)
                        .frame(width: 70, alignment: .leading)
                }
                .multilineTextAlignment(.leading)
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
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(hovering ? Theme.hover : .clear)
        .onHover { hovering = $0 }
    }
}

struct HerdMemberStatus: View {
    let paused: Bool

    var body: some View {
        HStack(spacing: 6) {
            Circle()
                .fill(paused ? Theme.danger : Tone.success.mark)
                .frame(width: 6, height: 6)
            Text(paused ? "Paused" : "Healthy")
        }
        .font(.system(size: 11.5))
        .foregroundStyle(paused ? Theme.danger : Theme.textSubtle)
        .accessibilityElement(children: .combine)
    }
}
