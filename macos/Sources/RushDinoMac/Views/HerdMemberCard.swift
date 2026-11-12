import RushDinoCore
import SwiftUI

struct HerdMemberCard: View {
    let agent: AgentSummary
    let resuming: Bool
    let open: () -> Void
    let resume: () -> Void
    @State private var hovering = false
    @FocusState private var focused: Bool


    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Button(action: open) {
                VStack(alignment: .leading, spacing: 16) {
                    HStack(alignment: .center, spacing: 12) {
                        AgentAvatar(id: agent.id, name: agent.name, size: 44)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(agent.name)
                                .font(.system(size: Theme.body, weight: .semibold))
                                .foregroundStyle(Theme.text)
                                .lineLimit(1)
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
                    }
                    .frame(maxWidth: .infinity, alignment: .topLeading)
                }
                .multilineTextAlignment(.leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .focused($focused)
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
        .padding(16)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
        .overlay {
            RoundedRectangle(cornerRadius: Theme.Radius.md)
                .strokeBorder(hovering ? Theme.borderStrong : Theme.border)
        }
        .focusRing(focused, radius: Theme.Radius.md)
        .onHover { hovering = $0 }
    }
}

/// Shared mission tags and available tool count.
struct HerdMemberTags: View {
    let agent: AgentSummary

    var body: some View {
        ForEach(commaList(agent.claimTags ?? ""), id: \.self) { tag in
            HerdTag(text: tag, emphasized: true)
        }
        let count = commaList(agent.tools).count
        HerdTag(text: "\(count) \(count == 1 ? "tool" : "tools")")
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
