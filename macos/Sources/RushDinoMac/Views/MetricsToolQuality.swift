import RushDinoCore
import SwiftUI

struct ToolQualityMetricsCard: View {
    let quality: ToolQualityMetrics
    @Bindable var store: AppStore

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            SectionTitle(text: "Tool call quality")
            Text("Execution outcomes and purpose estimates are separate. Jev estimates use redacted excerpts and do not prove task correctness.")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 150), alignment: .leading)], alignment: .leading, spacing: 12) {
                summary("Observed calls", quality.recordedCalls)
                summary("Completed", quality.completedCalls)
                summary("Jev assessed", quality.judgedCalls)
                summary("Repeated arguments", quality.repeatedCalls)
            }
            if quality.judgedCalls > 0 {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 150), alignment: .leading)], alignment: .leading, spacing: 12) {
                    summary("Likely unrelated tool", quality.likelyIrrelevant)
                    summary("Likely mismatched arguments", quality.likelyArgumentMismatch)
                    summary("Likely unhelpful result", quality.likelyUnhelpful)
                }
                Text("Flags use a Jev score below 40%. Each dimension is counted separately and can overlap; unassessed calls have no verdict.")
                    .font(.system(size: Theme.micro)).foregroundStyle(Theme.textMuted)
            }
            if !quality.technicalFailures.isEmpty {
                Text(quality.technicalFailures.map { "\(label($0.label)): \($0.count)" }.joined(separator: " · "))
                    .font(.system(size: Theme.secondary)).foregroundStyle(Theme.attention)
            }
            if !quality.judgeStatuses.isEmpty {
                Text(quality.judgeStatuses.map { "\(judgeLabel($0.label)): \($0.count)" }.joined(separator: " · "))
                    .font(.system(size: Theme.micro)).foregroundStyle(Theme.textMuted)
            }
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 240), spacing: 24, alignment: .topLeading)], alignment: .leading, spacing: 16) {
                groups("By tool", quality.byTool)
                groups("By agent", quality.byAgent)
                groups("By selection source", quality.bySource)
            }
            if quality.recentCalls.isEmpty {
                Text("New tool calls will appear here. Historical totals remain in the charts above.")
                    .font(.system(size: Theme.secondary)).foregroundStyle(Theme.textMuted)
            } else {
                SectionTitle(text: "Latest tool calls")
                ForEach(quality.recentCalls) { call in
                    DisclosureGroup {
                        VStack(alignment: .leading, spacing: 8) {
                            Text("\(call.agentId) · \(call.model) · \(label(call.selectionSource))")
                                .font(.system(size: Theme.micro)).foregroundStyle(Theme.textMuted)
                            if let failure = call.failureKind {
                                Text("\(label(failure))\(call.failureCode.map { " · \($0)" } ?? "")")
                                    .foregroundStyle(Theme.attention)
                            }
                            if call.judgeStatus == "evaluated" {
                                Text("Jev estimates · tool \(score(call.relevance)) · arguments \(score(call.argumentsAlignment)) · result \(score(call.usefulness))")
                                    .font(.system(size: Theme.secondary))
                            } else {
                                Text(judgeLabel(call.judgeStatus)).foregroundStyle(Theme.textMuted)
                            }
                            excerpt("Task", call.taskExcerpt)
                            excerpt("Arguments", call.argumentsExcerpt)
                            if let result = call.resultExcerpt { excerpt("Result", result) }
                            if let traceID = call.traceId {
                                Button("Open trace") { store.openToolTrace(traceID, spanID: call.spanId) }
                                    .controlSize(.small)
                            }
                        }
                        .font(.system(size: Theme.secondary))
                        .padding(.vertical, 8)
                        .textSelection(.enabled)
                    } label: {
                        HStack {
                            Text(call.toolName).font(.system(size: Theme.secondary, weight: .medium))
                            if call.repeatCount > 1 { Meta(text: "repeat \(call.repeatCount)") }
                            Spacer()
                            Meta(text: label(call.status))
                            if let duration = call.durationMs { Meta(text: MetricsFormat.duration(Double(duration))) }
                        }
                    }
                }
            }
        }
        .padding(16)
        .card()
    }

    private func summary(_ title: String, _ value: Int) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(MetricsFormat.compact(value)).font(.system(size: Theme.body, weight: .semibold))
            Meta(text: title)
        }
    }

    private func groups(_ title: String, _ items: [ToolQualityGroup]) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            SectionTitle(text: title)
            ForEach(items.prefix(10)) { item in
                VStack(alignment: .leading, spacing: 2) {
                    Text("\(label(item.label)) · \(item.calls) calls")
                        .font(.system(size: Theme.secondary))
                    Meta(text: "\(item.errors) failed · \(item.blocked) blocked · \(item.judged) assessed")
                    if item.judged > 0 { Meta(text: "Jev relevance \(score(item.avgRelevance))") }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func excerpt(_ title: String, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Meta(text: title)
            Text(text).font(.system(size: Theme.micro, design: .monospaced))
        }
    }

    private func score(_ value: Double?) -> String {
        value.map { String(format: "%.0f%%", $0 * 100) } ?? "—"
    }

    private func judgeLabel(_ value: String) -> String {
        switch value {
        case "unavailable": "Not assessed (disabled or no key)"
        case "not_ready": "Awaiting tool completion"
        case "pending": "Assessment pending"
        case "error": "Assessment failed"
        case "timeout": "Assessment timed out"
        case "skipped": "Assessment skipped (capacity)"
        case "evaluated": "Assessed by Jev"
        default: label(value)
        }
    }

    private func label(_ value: String) -> String {
        switch value {
        case "jev": "Jev"
        case "agent_search": "Agent discovery"
        case "core": "Core tools"
        case "unadvertised": "Schema not preloaded"
        case "invalid_arguments": "Rejected arguments"
        case "unknown_tool": "Tool unavailable in scope"
        case "disabled_tool": "Tool disabled"
        case "security_block": "Security block"
        case "policy_refusal": "Request refused"
        case "execution_error": "Execution error"
        case "succeeded": "Tool returned successfully"
        default: value.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }
}
