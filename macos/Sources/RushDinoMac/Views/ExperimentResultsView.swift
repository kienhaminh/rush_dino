import RushDinoCore
import SwiftUI

/// Per input: each Variant's Trials side by side with their outputs, diffs
/// and figures, the verdict controls, advisory blind judgements, and the
/// separate "Apply this side" and "Make default" actions.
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
                    Text("Run an input and every Variant’s Trials appear here, side by side, with their figures and diffs.")
                        .font(.system(size: 12.5))
                        .foregroundStyle(Theme.textSubtle)
                        .multilineTextAlignment(.center)
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical, 34)
                .padding(.horizontal, 24)
                .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
            } else {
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
    @State private var showsNote = false

    private var model: Experiments { store.experiments }
    private var verdict: VerdictState { model.verdict(for: input) }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            headerRow
            if expanded {
                VStack(alignment: .leading, spacing: 0) {
                    columns
                    verdictControls
                    judgements
                    outcome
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
                    verdictBadge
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

    @ViewBuilder private var verdictBadge: some View {
        if let saved = input.verdict {
            if saved.winnerTrialId != nil {
                LabPill(text: "Winner · \(variantName(saved.winnerVariantId))", positive: true)
            } else if saved.tie {
                LabPill(text: "Tie")
            } else {
                LabPill(text: "Verdict recorded")
            }
        } else {
            EmptyView()
        }
    }

    private func variantName(_ id: String?) -> String {
        input.variants.first { $0.variantId == id }?.name ?? "—"
    }

    private var columns: some View {
        let layout = HStack(alignment: .top, spacing: 12) {
            ForEach(input.variants) { variant in
                VariantColumn(store: store, input: input, variant: variant, showsDetails: showsDetails ?? detailsOpen)
                    .frame(minWidth: input.variants.count > 2 ? 250 : 0, maxWidth: .infinity, alignment: .topLeading)
            }
        }
        return Group {
            if input.variants.count > 2 {
                ScrollView(.horizontal) { layout }.scrollIndicators(.never)
            } else {
                layout
            }
        }
    }

    private var verdictControls: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 14) {
                LabDisclosure(title: "Figures and changes", isOpen: Binding(
                    get: { showsDetails ?? detailsOpen },
                    set: { showsDetails = $0 }
                ))
                Toggle("Tie", isOn: Binding(
                    get: { verdict.tie },
                    set: { _ in model.updateVerdict(input.id) { $0.toggleTie() } }
                ))
                .toggleStyle(.tickBox)
                .font(.system(size: 12))
                .foregroundStyle(Theme.textMuted)
                if !showsNote && verdict.note.isEmpty {
                    Button("Add note") { showsNote = true }
                        .buttonStyle(.plain)
                        .font(.system(size: 12))
                        .foregroundStyle(Theme.textSubtle)
                }
                Spacer(minLength: 8)
                Button {
                    Task { if let api = store.api { await model.judge(input.id, api: api) } }
                } label: {
                    Label("Blind judge", systemImage: "sparkles")
                }
                .buttonStyle(.labLink)
                .controlSize(.small)
                .disabled(model.busy.contains("judge:\(input.id)") || input.trials.filter { $0.trial.status == .completed }.count < 2)
                .hoverHint("Advisory: a model compares the outputs shuffled and unlabelled")
                Button(input.verdict == nil ? "Record verdict" : "Update verdict") {
                    Task { if let api = store.api { _ = await model.saveVerdict(input.id, api: api) } }
                }
                .buttonStyle(input.verdict == nil ? .primary : .secondary)
                .disabled(!verdict.canSave || verdict.matches(input.verdict) || model.busy.contains(input.id))
                .help(verdict.canSave ? "Save the winner, tie or unwanted outputs" : "Pick a winner with the trophy, mark a tie, or thumbs-down an output")
            }
            if showsNote || !verdict.note.isEmpty {
                TextField("Note", text: Binding(
                    get: { verdict.note },
                    set: { note in model.updateVerdict(input.id) { $0.note = note } }
                ))
                .textFieldStyle(.plain)
                .font(.system(size: 12.5))
                .padding(.horizontal, 10)
                .frame(height: 28)
                .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
            }
        }
        .padding(.top, 14)
    }

    @ViewBuilder private var judgements: some View {
        if !input.judgements.isEmpty {
            VStack(alignment: .leading, spacing: 5) {
                Text("Blind judge · advisory, never the verdict")
                    .font(.system(size: 11.5, weight: .semibold))
                    .foregroundStyle(Theme.attention)
                ForEach(input.judgements) { judgement in
                    let preferred = judgement.preferredTrialId.flatMap(input.trial)
                    let name = preferred.flatMap { trial in input.variants.first { $0.variantId == trial.trial.variantId }?.name }
                    HStack(spacing: 8) {
                        Text(judgement.model)
                            .font(.system(size: 11.5, design: .monospaced))
                            .foregroundStyle(Theme.textSubtle)
                        Text(judgement.tie ? "Tie" : name.map { "Prefers \($0)" } ?? judgement.status)
                            .font(.system(size: 12.5, weight: .semibold))
                        if let reason = judgement.reason {
                            Text(reason)
                                .font(.system(size: 12.5))
                                .foregroundStyle(Theme.textMuted)
                                .lineLimit(1)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        } else {
                            Spacer(minLength: 0)
                        }
                        if judgement.flag != nil {
                            Text("shares a Variant’s model")
                                .font(.system(size: 11.5))
                                .foregroundStyle(Theme.attention)
                        }
                        Button { store.openMetricsTrace(judgement.traceId) } label: {
                            Image(systemName: "point.3.connected.trianglepath.dotted").font(.system(size: 11))
                        }
                        .buttonStyle(.icon)
                        .controlSize(.small)
                        .hoverHint("Open the judge’s trace")
                    }
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Theme.attentionSurface, in: RoundedRectangle(cornerRadius: 10))
            .padding(.top, 12)
        }
    }

    /// Offered once a verdict names a winner; the two actions stay separate.
    @ViewBuilder private var outcome: some View {
        if let saved = input.verdict, let trialID = saved.winnerTrialId, let variantID = saved.winnerVariantId {
            let report = model.applied[trialID]
            let promotion = model.promotions[variantID]
            let live = promotion.map { $0.status == "pending" || $0.status == "applied" } ?? false
            VStack(alignment: .leading, spacing: 0) {
                Rectangle().fill(Theme.border).frame(height: 1).padding(.top, 14)
                HStack(spacing: 8) {
                    Text("Winner: \(variantName(variantID))\(input.trial(trialID).map { " · #\($0.trial.repeatIndex + 1)" } ?? "")")
                        .font(.system(size: 12.5, weight: .semibold))
                    Spacer()
                    if input.input.projectId != nil {
                        Button("Apply this side") {
                            Task { if let api = store.api { _ = await model.apply(trialID: trialID, api: api) } }
                        }
                        .buttonStyle(.labSoft)
                        .disabled(report != nil || model.busy.contains("apply:\(trialID)"))
                        .hoverHint("Writes the winning Trial’s file changes to the Project; conflicts are left untouched")
                    }
                    Button("Make default") {
                        Task { if let api = store.api { await model.promote(variantID: variantID, api: api) } }
                    }
                    .buttonStyle(.labSoft)
                    .disabled(live || model.busy.contains("promote:\(variantID)"))
                    .hoverHint("Promotes the winning Variant’s configuration through the risk tiers")
                }
                .padding(.top, 14)
                if let report {
                    Text("Applied \(report.applied.count), unchanged \(report.unchanged.count)"
                        + (report.conflicts.isEmpty ? "" : ", conflicts: \(report.conflicts.joined(separator: ", "))"))
                        .font(.system(size: 12))
                        .foregroundStyle(report.conflicts.isEmpty ? Theme.success : Theme.attention)
                        .padding(.top, 8)
                }
                if let promotion { PromotionRow(store: store, promotion: promotion).padding(.top, 10) }
            }
        }
    }
}

private struct VariantColumn: View {
    let store: AppStore
    let input: InputResults
    let variant: InputVariantResults
    let showsDetails: Bool

    private var completed: [TrialResult] { variant.trials.filter { $0.trial.status == .completed } }

    private var mean: String? {
        guard !completed.isEmpty else { return nil }
        let total = completed.reduce(0.0) { $0 + Double($1.figures.costMicroUsd) / 1_000_000 }
        return MetricsFormat.cost(total / Double(completed.count))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(variant.name)
                    .font(.system(size: 12.5, weight: .semibold))
                if let mean {
                    Text(showsDetails ? "\(completed.count) of \(variant.trials.count) completed, mean \(mean)" : "mean \(mean)")
                        .font(.system(size: 11.5))
                        .monospacedDigit()
                        .foregroundStyle(Theme.textSubtle)
                        .lineLimit(1)
                }
            }
            .padding(.bottom, -1)
            ForEach(variant.trials) { TrialColumn(store: store, input: input, result: $0, showsDetails: showsDetails) }
        }
    }
}

private struct PromotionRow: View {
    let store: AppStore
    let promotion: Promotion

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 8) {
                Circle().fill(dot).frame(width: 6, height: 6)
                Text(title).font(.system(size: 12.5, weight: .semibold))
                Spacer()
                HStack(spacing: 4) {
                    if promotion.status == "pending" {
                        Button("Approve") { decide("approve") }.buttonStyle(.labSoft)
                        Button("Reject") { decide("reject") }.buttonStyle(.labLinkDestructive)
                    } else if promotion.status == "applied" {
                        Button("Revert") { decide("revert") }.buttonStyle(.labSoft)
                    }
                }
                .controlSize(.small)
            }
            VStack(alignment: .leading, spacing: 2) {
                ForEach(promotion.changes, id: \.summary) { change in
                    Text("•  \(change.summary)")
                }
            }
            .font(.system(size: 12))
            .foregroundStyle(Theme.textSubtle)
            .padding(.leading, 14)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: 10))
    }

    private var dot: Color {
        switch promotion.status {
        case "pending": Theme.attentionFill
        case "applied": Tone.success.mark
        default: Theme.textSubtle
        }
    }

    private var title: String {
        switch promotion.status {
        case "pending": "Waiting for approval (high risk)"
        case "applied": promotion.tier == "low" ? "Applied (low risk)" : "Applied"
        case "rejected": "Rejected"
        case "reverted": "Reverted"
        default: promotion.status
        }
    }

    private func decide(_ action: String) {
        Task { if let api = store.api { await store.experiments.decide(promotion, action, api: api) } }
    }
}

/// One Trial: status, output, figures, diff, trace link and its verdict controls.
private struct TrialColumn: View {
    let store: AppStore
    let input: InputResults
    let result: TrialResult
    let showsDetails: Bool

    private var model: Experiments { store.experiments }
    private var verdict: VerdictState { model.verdict(for: input) }
    private var trial: Trial { result.trial }
    private var won: Bool { verdict.winnerTrialId == trial.id }
    private var rejected: Bool { verdict.rejected.contains(trial.id) }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 6) {
                Text("#\(trial.repeatIndex + 1) \(trial.status.label)")
                    .font(.system(size: 11.5, weight: .semibold))
                    .foregroundStyle(statusColor)
                Spacer()
                HStack(spacing: 0) {
                    Button { model.updateVerdict(input.id) { $0.pickWinner(trial) } } label: {
                        Image(systemName: won ? "trophy.fill" : "trophy")
                            .foregroundStyle(won ? Theme.success : Theme.icon)
                    }
                    .disabled(!VerdictState.canWin(trial))
                    .hoverHint("Winner")
                    Button { model.updateVerdict(input.id) { $0.toggleRejected(trial.id) } } label: {
                        Image(systemName: rejected ? "hand.thumbsdown.fill" : "hand.thumbsdown")
                            .foregroundStyle(rejected ? Theme.text : Theme.icon)
                    }
                    .hoverHint("Unwanted output")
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
            } else {
                brief
            }
        }
        .padding(EdgeInsets(top: 9, leading: 11, bottom: 10, trailing: 11))
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: 10))
        .overlay {
            if won { RoundedRectangle(cornerRadius: 10).strokeBorder(Theme.successFill, lineWidth: 1.5) }
        }
        .opacity(rejected ? 0.55 : 1)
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
            Text("\(MetricsFormat.cost(Double(f.costMicroUsd) / 1_000_000)) · \(f.calls) calls · \(f.toolCalls) tools · "
                + "\(f.failures) failures · p50 \(MetricsFormat.duration(f.latencyP50Ms)) · total \(MetricsFormat.duration(result.durationMs.map(Double.init)))")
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
