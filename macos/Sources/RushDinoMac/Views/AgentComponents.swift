import RushDinoCore
import SwiftUI

/// Section heading plus content, shared by the agent detail pane and editor.
struct AgentSection<Content: View>: View {
    let title: String
    var count: Int?
    var trailing: String?
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                SectionTitle(text: title, count: count)
                Spacer(minLength: 8)
                if let trailing { Meta(text: trailing) }
            }
            content
        }
    }
}

/// Stacks rows inside one card with hairline separators.
struct AgentRowCard<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Group(subviews: content) { rows in
                ForEach(Array(rows.enumerated()), id: \.offset) { index, row in
                    if index > 0 {
                        Rectangle().fill(Theme.border).frame(height: 1)
                    }
                    row
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .card()
    }
}

/// Name over an optional one-line explanation, e.g. a tool or skill.
struct AgentItemRow: View {
    let name: String
    let detail: String
    var mono = false

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(name)
                .font(.system(size: Theme.secondary, weight: .medium, design: mono ? .monospaced : .default))
            if !detail.isEmpty {
                Text(detail)
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.textMuted)
                    .lineLimit(2)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }
}

struct AgentStatus: View {
    let text: String
    let active: Bool

    var body: some View {
        HStack(spacing: 6) {
            Circle().fill(active ? Theme.success : Theme.textMuted).frame(width: 6, height: 6)
            Text(text).font(.system(size: Theme.secondary)).foregroundStyle(Theme.textMuted)
        }
    }
}

struct AgentAvatar: View {
    let agent: AgentSummary
    var size: CGFloat = 44

    var body: some View {
        Group {
            if agent.emoji.isEmpty {
                AppIcon(.user, size: size * 0.38)
                    .foregroundStyle(Theme.accentText)
            } else {
                Text(agent.emoji)
                    .font(.system(size: size * 0.55))
            }
        }
        .frame(width: size, height: size)
        .background(agent.teamRole == "pm" ? Theme.accentSurface : Theme.fill,
                    in: RoundedRectangle(cornerRadius: Theme.Radius.md))
        .overlay {
            RoundedRectangle(cornerRadius: Theme.Radius.md)
                .strokeBorder(Theme.border.opacity(0.8), lineWidth: 1)
        }
        .accessibilityLabel(agent.name)
    }
}

struct AgentGridCard: View {
    let agent: AgentSummary
    let resuming: Bool
    let open: () -> Void
    let resume: () -> Void
    @State private var hovering = false

    private var toolCount: Int { commaList(agent.tools).count }
    private var role: String { agent.teamRole == "pm" ? "Project manager" : (agent.teamRole ?? "Agent") }

    var body: some View {
        VStack(alignment: .leading, spacing: 13) {
            Button(action: open) {
                VStack(alignment: .leading, spacing: 12) {
                    HStack(spacing: 11) {
                        AgentAvatar(agent: agent)
                        VStack(alignment: .leading, spacing: 3) {
                            Text(agent.name)
                                .font(.system(size: Theme.secondary, weight: .semibold))
                                .foregroundStyle(Theme.text)
                                .lineLimit(1)
                            Text(role)
                                .font(.system(size: Theme.micro))
                                .foregroundStyle(Theme.textMuted)
                                .lineLimit(1)
                        }
                        Spacer(minLength: 4)
                        AgentStatus(text: agent.health.autoPaused ? "Paused" : "Available",
                                    active: !agent.health.autoPaused)
                            .lineLimit(1)
                    }
                    Text(agent.description.isEmpty ? "No description yet" : agent.description)
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textSubtle)
                        .lineLimit(2)
                        .frame(maxWidth: .infinity, minHeight: 38, maxHeight: 38, alignment: .topLeading)
                }
                .multilineTextAlignment(.leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Open \(agent.name)")

            HStack(spacing: 6) {
                if agent.teamRole == "pm" {
                    metadataTag("PM", icon: .key)
                }
                if let project = agent.projectName, !project.isEmpty {
                    metadataTag(project, icon: .folder)
                } else if agent.teamRole != "pm" {
                    metadataTag("\(toolCount) tools", icon: .wrench)
                }
                Spacer(minLength: 4)
                if agent.health.autoPaused {
                    Button("Resume", action: resume)
                        .controlSize(.small)
                        .disabled(resuming)
                        .help("Auto-paused after \(agent.health.consecutiveFailures) failures")
                }
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, minHeight: 146, alignment: .topLeading)
        .background(hovering ? Theme.fill : Theme.surface,
                    in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
        .overlay {
            RoundedRectangle(cornerRadius: Theme.Radius.lg)
                .strokeBorder(Theme.border, lineWidth: 1)
        }
        .onHover { hovering = $0 }
    }

    private func metadataTag(_ title: String, icon: AppIcon.Name) -> some View {
        Label(title, icon: icon)
            .font(.system(size: Theme.micro, weight: .medium))
            .foregroundStyle(agent.teamRole == "pm" ? Theme.accentText : Theme.textMuted)
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .background(agent.teamRole == "pm" ? Theme.accentSurface : Theme.fill,
                        in: RoundedRectangle(cornerRadius: Theme.Radius.sm))
            .lineLimit(1)
    }
}

struct AgentChips: View {
    let names: [String]

    var body: some View {
        FlowLayout(spacing: 6) {
            ForEach(names, id: \.self) { name in
                Text(name)
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.text)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(Theme.border, in: Capsule())
            }
        }
    }
}

struct FlowLayout: Layout {
    var spacing: CGFloat = 6

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        arrange(proposal: proposal, subviews: subviews).size
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for row in arrange(proposal: proposal, subviews: subviews).rows {
            let rowHeight = row.map(\.size.height).max() ?? 0
            var x = bounds.minX
            for item in row {
                subviews[item.index].place(
                    at: CGPoint(x: x, y: y + (rowHeight - item.size.height) / 2),
                    proposal: ProposedViewSize(item.size)
                )
                x += item.size.width + spacing
            }
            y += rowHeight + spacing
        }
    }

    private func arrange(
        proposal: ProposedViewSize,
        subviews: Subviews
    ) -> (size: CGSize, rows: [[(index: Int, size: CGSize)]]) {
        let maxWidth = proposal.width ?? .infinity
        var rows: [[(index: Int, size: CGSize)]] = [[]]
        var x: CGFloat = 0
        var widest: CGFloat = 0
        for (index, subview) in subviews.enumerated() {
            let size = subview.sizeThatFits(.unspecified)
            if x > 0, x + size.width > maxWidth {
                rows.append([])
                x = 0
            }
            rows[rows.count - 1].append((index, size))
            x += size.width + spacing
            widest = max(widest, x - spacing)
        }
        let height = rows.map { $0.map(\.size.height).max() ?? 0 }.reduce(0, +)
            + spacing * CGFloat(max(rows.count - 1, 0))
        return (CGSize(width: min(widest, maxWidth), height: height), rows)
    }
}

/// Splits a comma-separated list such as "read, write" into names.
func commaList(_ raw: String?) -> [String] {
    (raw ?? "").split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
}

/// The instructions body of a Markdown agent definition, without front matter.
func agentInstructions(_ runtime: AgentRuntime?, agentID: String) -> String {
    guard let content = runtime?.files.first(where: { $0.name == "\(agentID).md" })?.content,
          content.hasPrefix("---") else { return "" }
    let parts = content.components(separatedBy: "---")
    guard parts.count >= 3 else { return "" }
    return parts.dropFirst(2).joined(separator: "---").trimmingCharacters(in: .whitespacesAndNewlines)
}

/// Every tool an agent can be given: the server registry, the built-in
/// fallback list, and any configured names the registry does not know.
func agentToolCatalog(_ registered: [RegisteredToolItem], including names: [String]) -> [RegisteredToolItem] {
    var map: [String: RegisteredToolItem] = [:]
    for tool in RegisteredToolItem.fallbackTools + registered {
        map[tool.name] = tool
    }
    for name in names where map[name] == nil {
        map[name] = RegisteredToolItem(name: name)
    }
    return map.values.sorted { $0.name < $1.name }
}
