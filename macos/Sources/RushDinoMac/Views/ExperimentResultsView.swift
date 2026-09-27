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
                InputResultsCard(store: store, input: input)
            }
        }
    }
}

private struct InputResultsCard: View {
    let store: AppStore
    let input: InputResults

    private var model: Experiments { store.experiments }
    private var verdict: VerdictState { model.verdict(for: input) }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(input.input.input)
                .font(.system(size: Theme.body, weight: .semibold))
                .lineLimit(3)
                .textSelection(.enabled)
            ScrollView(.horizontal) {
                HStack(alignment: .top, spacing: 12) {
                    ForEach(input.variants) { variant in
                        VStack(alignment: .leading, spacing: 8) {
                            Text(variant.name).font(.system(size: Theme.secondary, weight: .semibold))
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
        .padding(16)
        .card(fill: Theme.surface)
    }

    private var verdictControls: some View {
        HStack(spacing: 12) {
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
            Spacer()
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
                        Button { store.openMetricsTrace(judgement.traceId) } label: { Image(systemName: "point.3.connected.trianglepath.dotted") }
                            .buttonStyle(.icon)
                            .hoverHint("Open the judge's trace")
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
                Button { model.updateVerdict(input.id) { $0.pickWinner(trial) } } label: {
                    Image(systemName: verdict.winnerTrialId == trial.id ? "trophy.fill" : "trophy")
                }
                .disabled(!VerdictState.canWin(trial))
                .hoverHint("Winner")
                Button { model.updateVerdict(input.id) { $0.toggleRejected(trial.id) } } label: {
                    Image(systemName: verdict.rejected.contains(trial.id) ? "hand.thumbsdown.fill" : "hand.thumbsdown")
                }
                .hoverHint("Unwanted output")
                Button { store.openMetricsTrace(trial.traceId) } label: {
                    Image(systemName: "point.3.connected.trianglepath.dotted")
                }
                .hoverHint("Open the Trial's trace")
            }
            .buttonStyle(.icon)
            if let output = trial.output {
                Text(output)
                    .font(.system(size: Theme.secondary))
                    .textSelection(.enabled)
                    .lineLimit(12)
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
