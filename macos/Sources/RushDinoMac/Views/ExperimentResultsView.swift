import RushDinoCore
import SwiftUI

/// Per model, figures over every Trial side by side; per input, each model's
/// Trials with their outputs, figures, diffs, `rushdino` calls and traces,
/// and "Apply this side" for a Trial's file changes.
struct ExperimentResultsView: View {
    let store: AppStore
    let results: ExperimentResults?
    @State private var open: [String: Bool] = [:]

    private var inputs: [InputResults] { results?.inputs ?? [] }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            LabSectionHeading(
                title: "Results",
                detail: inputs.isEmpty ? nil : "\(inputs.count) \(inputs.count == 1 ? "input" : "inputs")"
            )
            if inputs.isEmpty {
                VStack(spacing: 4) {
                    Text("No results yet").font(.system(size: Theme.secondary, weight: .semibold)).foregroundStyle(Theme.textMuted)
                    Text("Run an input and every model’s Trials appear here, side by side, with their figures and diffs.")
                        .font(.system(size: 12.5))
                        .foregroundStyle(Theme.textSubtle)
                        .multilineTextAlignment(.center)
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical, 34)
                .padding(.horizontal, 24)
                .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
            } else {
                if let models = results?.models, !models.isEmpty {
                    ModelSummary(models: models).padding(.bottom, 12)
                }
                VStack(spacing: 10) {
                    ForEach(inputs.reversed()) { input in
                        InputResultsCard(
                            store: store, input: input,
                            expanded: Binding(
                                get: { open[input.id] ?? (input.id == inputs.last?.id) },
                                set: { open[input.id] = $0 }
                            )
                        )
                    }
                }
            }
        }
    }
}

private struct InputResultsCard: View {
    let store: AppStore
    let input: InputResults
    @Binding var expanded: Bool
    @Environment(\.experimentDetailsOpen) private var detailsOpen
    @State private var showsDetails: Bool?

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            headerRow
            if expanded {
                VStack(alignment: .leading, spacing: 0) {
                    columns
                    detailsToggle
                }
                .padding(EdgeInsets(top: 2, leading: 14, bottom: 14, trailing: 14))
            }
        }
        .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(Theme.border))
    }

    private var headerRow: some View {
        Button {
            withAnimation(.easeOut(duration: 0.12)) { expanded.toggle() }
        } label: {
            HStack(spacing: 10) {
                Image(systemName: "chevron.right")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(Theme.icon)
                    .rotationEffect(.degrees(expanded ? 90 : 0))
                    .frame(width: 13)
                Text(input.input.input)
                    .font(.system(size: 13.5, weight: .semibold))
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .frame(maxWidth: .infinity, alignment: .leading)
                HStack(spacing: 8) {
                    Text(ExperimentTime.label(input.input.createdAt))
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.textSubtle)
                        .help("Ran in \(projectName)")
                }
                .fixedSize()
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)
            .contentShape(RoundedRectangle(cornerRadius: 14))
        }
        .buttonStyle(.plain)
        .accessibilityHint(expanded ? "Collapse" : "Expand")
    }

    private var projectName: String {
        input.input.projectId.map { id in store.projects.first { $0.id == id }?.name ?? id } ?? "Empty folder"
    }

    private var columns: some View {
        let layout = HStack(alignment: .top, spacing: 12) {
            ForEach(input.models) { column in
                ModelColumn(store: store, input: input, column: column, showsDetails: showsDetails ?? detailsOpen)
                    .frame(minWidth: input.models.count > 2 ? 250 : 0, maxWidth: .infinity, alignment: .topLeading)
            }
        }
        return Group {
            if input.models.count > 2 {
                ScrollView(.horizontal) { layout }.scrollIndicators(.never)
            } else {
                layout
            }
        }
    }

    private var detailsToggle: some View {
        LabDisclosure(title: "Figures, changes and commands", isOpen: Binding(
            get: { showsDetails ?? detailsOpen },
            set: { showsDetails = $0 }
        ))
        .padding(.top, 14)
    }
}

/// Every model's figures over all its Trials in the Experiment, side by side.
private struct ModelSummary: View {
    let models: [ModelResults]

    var body: some View {
        Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 6) {
            GridRow {
                ForEach(["Model", "Trials", "Cost", "Prompt", "Completion", "Cache hit", "p50", "p95", "Tools", "Failures"], id: \.self) {
                    Text($0).foregroundStyle(Theme.textSubtle)
                }
            }
            ForEach(models) { row in
                let f = row.figures
                GridRow {
                    Text(row.model).fontWeight(.semibold).lineLimit(1)
                    Text("\(row.trials)")
                    Text(MetricsFormat.cost(Double(f.costMicroUsd) / 1_000_000))
                    Text(f.tokens.prompt.formatted())
                    Text(f.tokens.completion.formatted())
                    Text(MetricsFormat.rate(f.cacheHitRate))
                    Text(MetricsFormat.duration(f.latencyP50Ms))
                    Text(MetricsFormat.duration(f.latencyP95Ms))
                    Text("\(f.toolCalls)")
                    Text("\(f.failures)")
                }
            }
        }
        .font(.system(size: 11.5))
        .monospacedDigit()
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
    }
}

private struct ModelColumn: View {
    let store: AppStore
    let input: InputResults
    let column: InputModelResults
    let showsDetails: Bool

    private var completed: [TrialResult] { column.trials.filter { $0.trial.status == .completed } }

    private var mean: String? {
        guard !completed.isEmpty else { return nil }
        let total = completed.reduce(0.0) { $0 + Double($1.figures.costMicroUsd) / 1_000_000 }
        return MetricsFormat.cost(total / Double(completed.count))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(column.model)
                    .font(.system(size: 12.5, weight: .semibold))
                    .help(store.experiments.options.profileName(column.profileId))
                if let mean {
                    Text(showsDetails ? "\(completed.count) of \(column.trials.count) completed, mean \(mean)" : "mean \(mean)")
                        .font(.system(size: 11.5))
                        .monospacedDigit()
                        .foregroundStyle(Theme.textSubtle)
                        .lineLimit(1)
                }
            }
            .padding(.bottom, -1)
            ForEach(column.trials) { TrialColumn(store: store, input: input, result: $0, showsDetails: showsDetails) }
        }
    }
}

/// One Trial: status, output, figures, diff, `rushdino` calls, trace link and apply.
private struct TrialColumn: View {
    let store: AppStore
    let input: InputResults
    let result: TrialResult
    let showsDetails: Bool

    private var model: Experiments { store.experiments }
    private var trial: Trial { result.trial }
    private var canApply: Bool {
        input.input.projectId != nil && !(result.diff?.files.isEmpty ?? true)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 6) {
                Text("#\(trial.repeatIndex + 1) \(trial.status.label)")
                    .font(.system(size: 11.5, weight: .semibold))
                    .foregroundStyle(statusColor)
                Spacer()
                HStack(spacing: 0) {
                    if canApply {
                        Button {
                            Task { if let api = store.api { _ = await model.apply(trialID: trial.id, api: api) } }
                        } label: {
                            Image(systemName: model.applied[trial.id] == nil ? "square.and.arrow.down" : "checkmark")
                        }
                        .disabled(model.applied[trial.id] != nil || model.busy.contains("apply:\(trial.id)"))
                        .hoverHint("Apply this side: writes the Trial’s file changes to the Project; conflicts are left untouched")
                    }
                    Button { store.openMetricsTrace(trial.traceId) } label: {
                        Image(systemName: "point.3.connected.trianglepath.dotted")
                    }
                    .hoverHint("Open the Trial’s trace")
                }
                .font(.system(size: 12))
                .buttonStyle(.icon)
                .controlSize(.small)
                .padding(.vertical, -4)
                .padding(.trailing, -5)
            }
            if let output = trial.output {
                Text(output)
                    .font(.system(size: 12.5))
                    .lineSpacing(3)
                    .lineLimit(4)
                    .textSelection(.enabled)
                    .padding(.top, 4)
            } else if let refusal = trial.workspaceRefusal {
                Text(refusal.summary).font(.system(size: 12.5)).foregroundStyle(Theme.danger).padding(.top, 4)
            } else if let error = trial.error {
                Text(error).font(.system(size: 12.5)).foregroundStyle(Theme.danger).padding(.top, 4)
            }
            if showsDetails {
                figures
                if let diff = result.diff { DiffList(diff: diff) }
                if let cli = trial.cli, !(cli.calls.isEmpty && cli.missed.isEmpty) { CliCalls(record: cli) }
            } else {
                brief
            }
            if let report = model.applied[trial.id] {
                Text("Applied \(report.applied.count), unchanged \(report.unchanged.count)"
                    + (report.conflicts.isEmpty ? "" : ", conflicts: \(report.conflicts.joined(separator: ", "))"))
                    .font(.system(size: 11.5))
                    .foregroundStyle(report.conflicts.isEmpty ? Theme.success : Theme.attention)
                    .padding(.top, 6)
            }
        }
        .padding(EdgeInsets(top: 9, leading: 11, bottom: 10, trailing: 11))
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: 10))
    }

    private var statusColor: Color {
        switch trial.status {
        case .completed: Theme.success
        case .failed: Theme.danger
        case .running: Theme.accentText
        default: Theme.textMuted
        }
    }

    private var brief: some View {
        var parts = [MetricsFormat.cost(Double(result.figures.costMicroUsd) / 1_000_000)]
        if let ms = result.durationMs { parts.append(MetricsFormat.duration(Double(ms))) }
        if let files = result.diff?.files.count, files > 0 { parts.append("\(files) \(files == 1 ? "file" : "files") changed") }
        return Text(parts.joined(separator: ", "))
            .font(.system(size: 11))
            .monospacedDigit()
            .foregroundStyle(Theme.textSubtle)
            .padding(.top, 5)
    }

    private var figures: some View {
        let f = result.figures
        return VStack(alignment: .leading, spacing: 0) {
            Text("\(f.tokens.prompt.formatted()) prompt · \(f.tokens.completion.formatted()) completion · \(f.tokens.cacheRead.formatted()) cached")
            Text("\(MetricsFormat.cost(Double(f.costMicroUsd) / 1_000_000)) · \(f.turns) turns · \(f.calls) calls · \(f.toolCalls) tools · "
                + "\(f.failures) failures · cache \(MetricsFormat.rate(f.cacheHitRate))")
            Text("p50 \(MetricsFormat.duration(f.latencyP50Ms)) · p95 \(MetricsFormat.duration(f.latencyP95Ms)) · total \(MetricsFormat.duration(result.durationMs.map(Double.init)))")
        }
        .font(.system(size: 11))
        .monospacedDigit()
        .lineSpacing(1.5)
        .foregroundStyle(Theme.textSubtle)
        .padding(.top, 5)
    }
}

private struct DiffList: View {
    let diff: DiffSummary

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(diff.files) { file in
                HStack(spacing: 8) {
                    Text(file.path)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if file.binary {
                        Text("binary")
                    } else {
                        Text("+\(file.linesAdded ?? 0)").foregroundStyle(Theme.success)
                        Text("−\(file.linesRemoved ?? 0)").foregroundStyle(Theme.danger)
                    }
                }
            }
            if let preview = diff.applyPreview, !preview.conflicts.isEmpty {
                Text("Would conflict: \(preview.conflicts.joined(separator: ", "))").foregroundStyle(Theme.attention)
            }
            if !diff.excludedChanged.isEmpty {
                Text("Never applied: \(diff.excludedChanged.joined(separator: ", "))")
            }
        }
        .font(.system(size: 11, design: .monospaced))
        .foregroundStyle(Theme.textMuted)
        .padding(.top, 6)
        .overlay(alignment: .top) { Rectangle().fill(Theme.border).frame(height: 1) }
        .padding(.top, 6)
    }
}

/// The `rushdino` calls a Trial made and the expected ones it never ran (ADR 0055).
private struct CliCalls: View {
    let record: TrialCliRecord

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(Array(record.calls.enumerated()), id: \.offset) { _, call in
                HStack(spacing: 8) {
                    Text(call.command)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Text(call.fixture == nil ? "no fixture" : "exit \(call.exitCode)")
                        .foregroundStyle(call.fixture == nil ? Theme.attention : Theme.textSubtle)
                }
            }
            ForEach(record.missed, id: \.self) { command in
                Text("Never ran: \(command)").foregroundStyle(Theme.attention)
            }
        }
        .font(.system(size: 11, design: .monospaced))
        .foregroundStyle(Theme.textMuted)
        .padding(.top, 6)
        .overlay(alignment: .top) { Rectangle().fill(Theme.border).frame(height: 1) }
        .padding(.top, 6)
    }
}

extension EnvironmentValues {
    @Entry var experimentDetailsOpen = false
}

enum ExperimentTime {
    /// "Today, 17:48", "Yesterday, 17:20" or "3 Oct, 17:48" from an RFC 3339 timestamp.
    static func label(_ timestamp: String, now: Date = Date(), calendar: Calendar = .current) -> String {
        guard let date = ServerDate.parse(timestamp, fraction: .dropped) else { return timestamp }
        let time = ServerDate.time(date)
        if calendar.isDate(date, inSameDayAs: now) { return "Today, \(time)" }
        if let yesterday = calendar.date(byAdding: .day, value: -1, to: now), calendar.isDate(date, inSameDayAs: yesterday) {
            return "Yesterday, \(time)"
        }
        return ServerDate.dayMonth(date) + ", " + time
    }
}
