import RushDinoCore
import SwiftUI

/// A run of consecutive tool calls folded into one "N steps" line.
struct ToolStepsView: View {
    let steps: [ToolStep]
    let live: Bool
    var inspectTask: ((String, String?) -> Void)?
    @State private var expanded = false

    private var running: ToolStep? {
        live ? steps.last { $0.state == .running } : nil
    }

    private var failures: Int { steps.filter { $0.state == .failed }.count }

    private var title: String {
        if let running { return "Running \(running.name)…" }
        return steps.count == 1 ? "1 step" : "\(steps.count) steps"
    }

    private var names: String {
        var unique: [String] = []
        for step in steps where !unique.contains(step.name) { unique.append(step.name) }
        let shown = unique.prefix(3).joined(separator: " · ")
        return unique.count > 3 ? "\(shown) +\(unique.count - 3)" : shown
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                withAnimation(.easeOut(duration: 0.15)) { expanded.toggle() }
            } label: {
                HStack(spacing: 7) {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 9, weight: .semibold))
                        .foregroundStyle(Theme.textMuted)
                        .rotationEffect(.degrees(expanded ? 90 : 0))
                        .frame(width: 10)
                    if running != nil {
                        ProgressView().controlSize(.mini)
                    }
                    Text(title)
                        .font(.system(size: Theme.secondary, weight: .medium))
                        .foregroundStyle(Theme.text)
                    Meta(text: names)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    if failures > 0 {
                        Text("\(failures) failed")
                            .font(.system(size: Theme.micro, design: .monospaced))
                            .foregroundStyle(Theme.danger)
                    }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            VStack(alignment: .leading, spacing: 2) {
                ForEach(steps) { StepRow(step: $0, live: live, inspectTask: inspectTask) }
            }
            .padding(.top, 6)
            .padding(.leading, 17)
            .frame(maxWidth: .infinity, alignment: .leading)
            .fixedSize(horizontal: false, vertical: true)
            .frame(height: expanded ? nil : 0, alignment: .top)
            .opacity(expanded ? 1 : 0)
            .clipped()
            .allowsHitTesting(expanded)
            .accessibilityHidden(!expanded)
        }
    }
}

/// One tool call; click to see its arguments and result. A `command`
/// step names its command, status and execution, and opens the task's
/// Activity inspector.
private struct StepRow: View {
    let step: ToolStep
    let live: Bool
    var inspectTask: ((String, String?) -> Void)?
    @State private var open = false
    @State private var hovering = false

    private var command: CommandStepSummary? {
        step.name == "command" ? CommandStepSummary(result: step.result) : nil
    }

    private var hasDetail: Bool { step.arguments != nil || !(step.result ?? "").isEmpty }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Button {
                if hasDetail { open.toggle() }
            } label: {
                HStack(spacing: 8) {
                    glyph.frame(width: 12)
                    Text(step.name)
                        .font(.system(size: Theme.secondary, design: .monospaced))
                        .foregroundStyle(Theme.text)
                    if let command {
                        Meta(text: [
                            command.commandId,
                            command.errorCode ?? command.status.replacingOccurrences(of: "_", with: " "),
                            command.executionId.map { "execution …\($0.suffix(8))" },
                        ].compactMap { $0 }.joined(separator: " · "))
                        .lineLimit(1)
                    } else if let summary = step.argumentSummary, !summary.isEmpty {
                        Meta(text: summary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                    Spacer(minLength: 0)
                    if let inspectTask, let task = command?.taskId {
                        Button("Inspect") { inspectTask(task, command?.executionId) }
                            .buttonStyle(.ghost)
                            .font(.system(size: Theme.micro, weight: .medium))
                            .hoverHint("Open this task's executions")
                    }
                }
                .padding(.horizontal, 6)
                .padding(.vertical, 3)
                .background(hovering && hasDetail ? Theme.fill : .clear, in: RoundedRectangle(cornerRadius: Theme.Radius.sm))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .onHover { hovering = $0 }
            if open { detail }
        }
    }

    @ViewBuilder private var glyph: some View {
        switch step.state {
        case .running where live:
            ProgressView().controlSize(.mini)
        case .running:
            Mark(text: "–", color: Theme.textMuted)
        case .done:
            Mark(text: "✓", color: Theme.success)
        case .failed:
            Mark(text: "✕", color: Theme.danger)
        }
    }

    private var detail: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let arguments = step.arguments, arguments != .null {
                DetailBlock(title: "Input", text: arguments.stringValue ?? arguments.pretty)
            }
            if let result = step.result, !result.isEmpty {
                DetailBlock(title: step.state == .failed ? "Error" : "Output", text: result)
            }
        }
        .padding(10)
        .card(fill: Theme.fill)
        .padding(.leading, 26)
    }
}

private struct Mark: View {
    let text: String
    let color: Color

    var body: some View {
        Text(text)
            .font(.system(size: Theme.micro, weight: .semibold, design: .monospaced))
            .foregroundStyle(color)
    }
}

private struct DetailBlock: View {
    let title: String
    let text: String

    private static let limit = 4000

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            SectionTitle(text: title, size: .panel)
            ScrollView {
                Text(text.count > Self.limit ? String(text.prefix(Self.limit)) + "\n…" : text)
                    .font(.system(size: Theme.micro, design: .monospaced))
                    .foregroundStyle(Theme.text)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(maxHeight: 200)
            .fixedSize(horizontal: false, vertical: true)
        }
    }
}
