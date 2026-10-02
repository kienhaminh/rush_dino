import RushDinoCore
import SwiftUI

struct ChatWorkingStatus: View {
    let steps: [ToolStep]
    let since: Date
    var stopping = false
    @State private var expanded = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var current: ToolStep? { steps.last { $0.state == .running } }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button { expanded.toggle() } label: {
                HStack(spacing: 8) {
                    if reduceMotion {
                        AppIcon(.history, size: 14).foregroundStyle(Theme.textMuted)
                    } else {
                        ProgressView().controlSize(.small)
                    }
                    Text(stopping ? "Stopping…" : current.map { stepTitle($0.name) } ?? "Preparing the reply…")
                        .lineLimit(1).layoutPriority(1)
                    if !steps.isEmpty {
                        Text("\(steps.count) \(steps.count == 1 ? "step" : "steps")")
                            .foregroundStyle(Theme.textSubtle)
                            .fixedSize()
                    }
                    TimelineView(.periodic(from: since, by: 0.1)) { context in
                        Text(String(format: "%.1fs", max(0, context.date.timeIntervalSince(since))))
                            .font(.system(size: 12, design: .monospaced))
                            .foregroundStyle(Theme.textSubtle)
                    }
                    .accessibilityHidden(true)
                    AppIcon(expanded ? .chevU : .chevD, size: 12)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(stopping ? "RushDino is stopping" : "RushDino is working")
            .accessibilityValue(current.map { stepTitle($0.name) } ?? "Preparing the reply")
            .accessibilityHint(expanded ? "Hide steps" : "Show steps")
            if expanded {
                VStack(alignment: .leading, spacing: 9) {
                    ForEach(steps) { step in
                        HStack(spacing: 8) {
                            AppIcon(step.state == .done ? .checkCircle : step.state == .failed ? .warning : .history, size: 14)
                                .foregroundStyle(step.state == .failed ? Theme.danger : Theme.textMuted)
                            Text(stepTitle(step.name)).lineLimit(2)
                            Spacer(minLength: 0)
                            Text(step.state == .done ? "Done" : step.state == .failed ? "Failed" : "Running")
                                .foregroundStyle(Theme.textSubtle)
                        }
                    }
                    if current == nil {
                        Text("Preparing the reply…").foregroundStyle(Theme.textMuted)
                    }
                }
                .font(.system(size: Theme.secondary - 1))
                .padding(.top, 12)
            }
            if stopping {
                Text("Waiting for the active step to finish.")
                    .font(.system(size: Theme.secondary - 1))
                    .padding(.top, 8)
            }
        }
        .font(.system(size: Theme.secondary))
        .foregroundStyle(Theme.textMuted)
        .padding(.horizontal, 15)
        .padding(.vertical, 10)
        .background(Theme.fill, in: chatStatusShape)
    }

    private func stepTitle(_ name: String) -> String {
        switch name {
        case "file_read": "Reading files…"
        case "file_write", "file_edit": "Updating files…"
        case "web_search", "search": "Searching…"
        case "command", "exec.process", "exec.script": "Running a command…"
        default: "Running \(name)…"
        }
    }
}

struct PendingDecisionNotice: View {
    let title: String
    let subtitle: String
    let maxWidth: CGFloat
    let show: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Circle().fill(Theme.attentionFill).frame(width: 6, height: 6)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).fontWeight(.semibold)
                Text(subtitle)
                    .font(.system(size: Theme.secondary - 1))
                    .foregroundStyle(Theme.textMuted)
                    .lineLimit(1).truncationMode(.middle)
            }
            .layoutPriority(1)
            Button("Review", action: show)
                .buttonStyle(.secondary)
                .controlSize(.small)
                .help("Open Decisions")
        }
        .font(.system(size: Theme.secondary))
        .padding(.leading, 15)
        .padding(.trailing, 8)
        .padding(.vertical, 9)
        .background(Theme.attentionSurface, in: chatStatusShape)
        .frame(maxWidth: maxWidth, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("\(title): needs your decision")
    }
}

struct ChatFailureNotice: View {
    let failure: ChatFailure
    let retry: () -> Void
    let openTrace: () -> Void
    var canRetry = true

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            AppIcon(.warning, size: 15).foregroundStyle(Theme.danger)
            VStack(alignment: .leading, spacing: 8) {
                Text("The reply stopped").fontWeight(.semibold)
                if !failure.partialReply.isEmpty {
                    MarkdownText(source: failure.partialReply)
                }
                Text(failure.message).textSelection(.enabled)
                Text("This turn has stopped. Review the trace before trying again.")
                    .foregroundStyle(Theme.textMuted)
                HStack(spacing: 8) {
                    Button("Retry", action: retry).buttonStyle(.secondary).disabled(!canRetry)
                    Button("Open trace", action: openTrace).buttonStyle(.textLink)
                }
                .controlSize(.small)
            }
        }
        .font(.system(size: Theme.secondary))
        .padding(15)
        .background(Theme.fill, in: chatStatusShape)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("RushDino: The reply stopped")
    }
}

private var chatStatusShape: UnevenRoundedRectangle {
    UnevenRoundedRectangle(cornerRadii: .init(
        topLeading: 12, bottomLeading: 4, bottomTrailing: 12, topTrailing: 12
    ))
}
