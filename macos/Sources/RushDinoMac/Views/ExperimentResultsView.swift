import RushDinoCore
import SwiftUI

/// Per input: each Variant's Trials side by side with their outputs, diffs
/// and figures, the verdict controls, advisory blind judgements, and the
/// separate "Apply this side" and "Make default" actions.
struct ExperimentResultsView: View {
    let store: AppStore
    let results: ExperimentResults

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            SectionTitle(text: "Results")
            ForEach(results.inputs.reversed()) { input in
                InputResultsCard(
                    store: store,
                    input: input,
                    initiallyExpanded: input.id == results.inputs.last?.id
                )
            }
        }
    }
}

private struct InputResultsCard: View {
    let store: AppStore
    let input: InputResults
    let initiallyExpanded: Bool
    @Environment(\.workspaceContentWidth) private var contentWidth
    @State private var expanded = false
    private var narrow: Bool { contentWidth < 1050 }

    private var model: Experiments { store.experiments }
    private var verdict: VerdictState { model.verdict(for: input) }

    var body: some View {
        DisclosureGroup(isExpanded: $expanded) {
            VStack(alignment: .leading, spacing: 12) {
                ScrollView(.horizontal) {
                    HStack(alignment: .top, spacing: 12) {
                        ForEach(input.variants) { variant in
                            VStack(alignment: .leading, spacing: 8) {
                                variantHeading(variant)
                                ForEach(variant.trials) { TrialColumn(store: store, input: input, result: $0) }
                            }
                            .frame(width: 320, alignment: .topLeading)
                        }
                    }
                }
                verdictControls
                judgements
                outcome
            }
            .padding(.top, 10)
        } label: {
            HStack(spacing: 8) {
                Text(input.input.input)
                    .font(.system(size: Theme.secondary, weight: .semibold))
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .foregroundStyle(Theme.text)
                Spacer(minLength: 8)
                StatusBadge(text: verdictLabel, tone: verdictTone)
                if let projectID = input.input.projectId {
                    Meta(text: projectID).lineLimit(1)
                }
                Meta(text: input.input.createdAt)
                    .lineLimit(1)
            }
        }
        .padding(16)
        .card(fill: Theme.surface)
        .onAppear { if initiallyExpanded { expanded = true } }
    }

    private func variantHeading(_ variant: InputVariantResults) -> some View {
        let completed = variant.trials.filter { $0.trial.status == .completed }
        let meanCost = completed.isEmpty ? nil : Double(completed.reduce(0) { $0 + $1.figures.costMicroUsd })
            / Double(completed.count) / 1_000_000
        return HStack(alignment: .firstTextBaseline, spacing: 7) {
            Text(variant.name)
                .font(.system(size: Theme.secondary, weight: .semibold))
                .lineLimit(1)
            Spacer(minLength: 2)
            if !variant.trials.isEmpty {
                Meta(text: "\(completed.count) of \(variant.trials.count) · "
                     + (meanCost.map(MetricsFormat.cost) ?? "no completed cost"))
                    .lineLimit(1)
            }
        }
    }

    private var verdictLabel: String {
        guard let verdict = input.verdict else { return "No verdict yet" }
        if verdict.tie { return "Tie" }
        if let winner = verdict.winnerVariantId,
           let variant = input.variants.first(where: { $0.variantId == winner }) { return "Winner · \(variant.name)" }
        return "Verdict recorded"
    }

    private var verdictTone: Tone {
        guard let verdict = input.verdict else { return .neutral }
        return verdict.winnerTrialId != nil ? .success : .neutral
    }

    private var verdictControls: some View {
        (narrow ? AnyLayout(VStackLayout(alignment: .leading, spacing: 12)) : AnyLayout(HStackLayout(spacing: 12))) {
            Toggle("Tie", isOn: Binding(
                get: { verdict.tie },
                set: { _ in model.updateVerdict(input.id) { $0.toggleTie() } }
            ))
            .toggleStyle(.tickBox)
            TextField("Note", text: Binding(
                get: { verdict.note },
                set: { note in model.updateVerdict(input.id) { $0.note = note } }
            ))
            .frame(maxWidth: 320)
            Button(input.verdict == nil ? "Record verdict" : "Update verdict") {
                Task { if let api = store.api { _ = await model.saveVerdict(input.id, api: api) } }
            }
            .disabled(!verdict.canSave || verdict.matches(input.verdict) || model.busy.contains(input.id))
            if !narrow { Spacer() }
            Button("Blind judge") {
                Task { if let api = store.api { await model.judge(input.id, api: api) } }
            }
            .disabled(model.busy.contains("judge:\(input.id)") || input.trials.filter { $0.trial.status == .completed }.count < 2)
            .hoverHint("Advisory: a model compares the outputs shuffled and unlabelled")
        }
    }

    @ViewBuilder private var judgements: some View {
        if !input.judgements.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                SectionTitle(text: "Blind judge", size: .panel)
                Meta(text: "Advisory only. It never decides the verdict.")
                ForEach(input.judgements) { judgement in
                    let preferred = judgement.preferredTrialId.flatMap(input.trial)
                    let name = preferred.flatMap { trial in input.variants.first { $0.variantId == trial.trial.variantId }?.name }
                    HStack(spacing: 8) {
                        Meta(text: judgement.model)
                        Text(judgement.tie ? "Tie" : name.map { "Prefers \($0)" } ?? judgement.status)
                            .font(.system(size: Theme.secondary))
                        if let reason = judgement.reason { Meta(text: reason).lineLimit(1) }
                        if judgement.flag != nil { Meta(text: "shares a Variant's model").foregroundStyle(Theme.attention) }
                        Button { store.openMetricsTrace(judgement.traceId) } label: { AppIcon(.trace) }
                            .buttonStyle(.icon)
                            .hoverHint("Open the judge's trace")
                            .accessibilityLabel("Open the judge's trace")
                    }
                }
            }
        }
    }

    /// Offered once a verdict names a winner; the two actions stay separate.
    @ViewBuilder private var outcome: some View {
        if let saved = input.verdict, let trialID = saved.winnerTrialId, let variantID = saved.winnerVariantId {
            let report = model.applied[trialID]
            let promotion = model.promotions[variantID]
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 12) {
                    if input.input.projectId != nil {
                        Button("Apply this side") {
                            Task { if let api = store.api { _ = await model.apply(trialID: trialID, api: api) } }
                        }
                        .disabled(model.busy.contains("apply:\(trialID)"))
                        .hoverHint("Writes the winning Trial's file changes to the Project; conflicts are left untouched")
                    }
                    Button("Make default") {
                        Task { if let api = store.api { await model.promote(variantID: variantID, api: api) } }
                    }
                    .disabled(model.busy.contains("promote:\(variantID)"))
                    .hoverHint("Promotes the winning Variant's configuration through the risk tiers")
                }
                if let report {
                    Meta(text: "Applied \(report.applied.count), unchanged \(report.unchanged.count)"
                        + (report.conflicts.isEmpty ? "" : ", conflicts: \(report.conflicts.joined(separator: ", "))"))
                        .foregroundStyle(report.conflicts.isEmpty ? Theme.success : Theme.attention)
                }
                if let promotion { PromotionRow(store: store, promotion: promotion) }
            }
        }
    }
}

private struct PromotionRow: View {
    let store: AppStore
    let promotion: Promotion

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                Text(title).font(.system(size: Theme.secondary, weight: .semibold))
                if promotion.status == "pending" {
                    Button("Approve") { decide("approve") }
                    Button("Reject") { decide("reject") }
                } else if promotion.status == "applied" {
                    Button("Revert") { decide("revert") }
                }
            }
            .controlSize(.small)
            ForEach(promotion.changes, id: \.summary) { Meta(text: $0.summary) }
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

    private var model: Experiments { store.experiments }
    private var verdict: VerdictState { model.verdict(for: input) }
    private var trial: Trial { result.trial }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Text("#\(trial.repeatIndex + 1) \(trial.status.label)")
                    .font(.system(size: Theme.micro, weight: .semibold))
                    .foregroundStyle(trial.status == .completed ? Theme.success : Theme.textMuted)
                Spacer()
                Button { model.updateVerdict(input.id) { $0.pickWinner(trial) } } label: { AppIcon(.trophy) }
                .disabled(!VerdictState.canWin(trial))
                .hoverHint("Winner")
                .accessibilityLabel(verdict.winnerTrialId == trial.id ? "Selected winner" : "Select as winner")
                .foregroundStyle(verdict.winnerTrialId == trial.id ? Theme.success : Theme.textMuted)
                .overlay {
                    if verdict.winnerTrialId == trial.id {
                        RoundedRectangle(cornerRadius: 6).strokeBorder(Theme.borderStrong, lineWidth: 1)
                    }
                }
                .accessibilityValue(verdict.winnerTrialId == trial.id ? "Selected" : "Not selected")
                Button { model.updateVerdict(input.id) { $0.toggleRejected(trial.id) } } label: {
                    AppIcon(.thumbsDown)
                }
                .hoverHint("Unwanted output")
                .accessibilityLabel(verdict.rejected.contains(trial.id) ? "Remove unwanted output mark" : "Mark as unwanted output")
                .foregroundStyle(verdict.rejected.contains(trial.id) ? Theme.danger : Theme.textMuted)
                .overlay {
                    if verdict.rejected.contains(trial.id) {
                        RoundedRectangle(cornerRadius: 6).strokeBorder(Theme.borderStrong, lineWidth: 1)
                    }
                }
                .accessibilityValue(verdict.rejected.contains(trial.id) ? "Selected" : "Not selected")
                Button { store.openMetricsTrace(trial.traceId) } label: {
                    AppIcon(.trace)
                }
                .hoverHint("Open the Trial's trace")
                .accessibilityLabel("Open the Trial's trace")
            }
            .buttonStyle(.icon)
            if let output = trial.output {
                Text(output)
                    .font(.system(size: Theme.secondary))
                    .textSelection(.enabled)
                    .lineLimit(4)
            } else if let refusal = trial.workspaceRefusal {
                Meta(text: refusal.summary).foregroundStyle(Theme.danger)
            } else if let error = trial.error {
                Meta(text: error).foregroundStyle(Theme.danger)
            }
            figures
            if let diff = result.diff { DiffList(diff: diff) }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.sunken, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
        .overlay {
            if verdict.winnerTrialId == trial.id {
                RoundedRectangle(cornerRadius: Theme.Radius.md).stroke(Theme.accent, lineWidth: 1)
            }
        }
    }

    private var figures: some View {
        let f = result.figures
        return VStack(alignment: .leading, spacing: 2) {
            Meta(text: "\(f.tokens.prompt.formatted()) prompt · \(f.tokens.completion.formatted()) completion · "
                + "\(f.tokens.cacheRead.formatted()) cached")
            Meta(text: "\(MetricsFormat.cost(Double(f.costMicroUsd) / 1_000_000)) · \(f.calls) calls · "
                + "\(f.toolCalls) tools · \(f.failures) failures")
            Meta(text: "p50 \(MetricsFormat.duration(f.latencyP50Ms)) · total \(MetricsFormat.duration(result.durationMs.map(Double.init)))")
        }
    }
}

private struct DiffList: View {
    let diff: DiffSummary

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Meta(text: "\(diff.filesChanged) files · +\(diff.linesAdded) −\(diff.linesRemoved)")
            ForEach(diff.files) { file in
                HStack(spacing: 6) {
                    Text(file.path).font(.system(size: Theme.micro, design: .monospaced)).lineLimit(1)
                    Spacer()
                    if file.binary {
                        Meta(text: "binary")
                    } else {
                        Text("+\(file.linesAdded ?? 0)").foregroundStyle(Theme.success)
                        Text("−\(file.linesRemoved ?? 0)").foregroundStyle(Theme.danger)
                    }
                }
                .font(.system(size: Theme.micro))
            }
            if let preview = diff.applyPreview, !preview.conflicts.isEmpty {
                Meta(text: "Would conflict: \(preview.conflicts.joined(separator: ", "))").foregroundStyle(Theme.attention)
            }
            if !diff.excludedChanged.isEmpty {
                Meta(text: "Never applied: \(diff.excludedChanged.joined(separator: ", "))")
            }
        }
    }
}
