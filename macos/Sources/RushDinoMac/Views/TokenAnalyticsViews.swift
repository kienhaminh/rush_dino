import Charts
import RushDinoCore
import SwiftUI

/// The selected token analytics section of the Metrics screen.
struct TokenAnalyticsPane: View {
    @Bindable var store: AppStore

    private var analytics: TokenAnalytics { store.tokenAnalytics }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            if let error = analytics.error {
                ErrorBanner(message: error) { analytics.error = nil }
            }
            switch analytics.section {
            case .overview: EmptyView()
            case .breakdown: BreakdownPane(store: store)
            case .compare: ComparePane(store: store)
            case .bottlenecks: BottlenecksPane(store: store)
            case .epochs: EpochsPane(store: store)
            }
            if analytics.loading {
                ProgressView().controlSize(.small)
            }
        }
    }
}

/// Stacked estimated prompt tokens per breakdown part, over time or per Agent or model.
struct BreakdownPane: View {
    @Bindable var store: AppStore

    private var analytics: TokenAnalytics { store.tokenAnalytics }

    static let partColors: [Color] = [
        Theme.accent, Theme.accent.opacity(0.7), Theme.accent.opacity(0.45), Theme.teal,
        Theme.sky, Theme.rose, Theme.amber, Theme.borderStrong,
    ]

    private struct Segment: Identifiable {
        let group: String
        let part: PromptPart
        let tokens: Double
        var id: String { group + "/" + part.rawValue }
    }

    private var segments: [Segment] {
        analytics.breakdownGroups.flatMap { group in
            let totals = group.figures.promptBreakdownTotals
            return PromptPart.allCases.compactMap { part -> Segment? in
                guard let tokens = totals[part.rawValue], tokens > 0 else { return nil }
                return Segment(group: group.key ?? "main", part: part, tokens: tokens)
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                SectionTitle(text: "Prompt breakdown")
                Spacer()
                SegmentedControl(label: "By", selection: Binding(
                    get: { analytics.breakdownDimension },
                    set: { value in
                        analytics.breakdownDimension = value
                        Task { await store.loadTokenAnalytics() }
                    }
                ), options: TokenAnalytics.breakdownDimensions, title: \.rawValue.capitalized)
                .controlSize(.small)
                .fixedSize()
            }
            if segments.isEmpty {
                Meta(text: "No LLM calls with a prompt breakdown in this range.")
            } else {
                Chart(segments) { segment in
                    BarMark(
                        x: .value("Group", segment.group),
                        y: .value("Tokens", segment.tokens)
                    )
                    .foregroundStyle(by: .value("Part", segment.part.label))
                }
                .chartForegroundStyleScale(domain: PromptPart.allCases.map(\.label), range: Self.partColors)
                .frame(height: 280)
                Meta(text: "Estimated tokens scaled to provider-reported prompt tokens; skill and agent indexes sit inside L2 slow.")
            }
        }
        .padding(16)
        .card(fill: Theme.surface)
    }
}

/// Cohort A and B side by side with B − A.
struct ComparePane: View {
    @Bindable var store: AppStore
    @Environment(\.workspaceContentWidth) private var contentWidth
    private var narrow: Bool { contentWidth < 684 }

    private var analytics: TokenAnalytics { store.tokenAnalytics }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            (narrow ? AnyLayout(VStackLayout(alignment: .leading, spacing: 16)) : AnyLayout(HStackLayout(alignment: .top, spacing: 16))) {
                CohortPicker(title: "Cohort A", store: store, filter: Binding(
                    get: { analytics.cohortA }, set: { analytics.cohortA = $0 }
                ))
                CohortPicker(title: "Cohort B", store: store, filter: Binding(
                    get: { analytics.cohortB }, set: { analytics.cohortB = $0 }
                ))
            }
            if let comparison = analytics.comparison, let a = comparison.a?.figures,
               let b = comparison.b?.figures, let delta = comparison.delta {
                ScrollView(.horizontal) {
                    CompareTable(a: a, b: b, delta: delta)
                        .frame(minWidth: 520)
                }
                if let through = comparison.rolledUpThrough {
                    Meta(text: "Days through \(through) come from daily rollups; latency there is approximate.")
                }
            }
        }
    }
}

private struct CohortPicker: View {
    let title: String
    @Bindable var store: AppStore
    @Binding var filter: CohortFilter

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            SectionTitle(text: title)
            ForEach(TokenAnalytics.cohortDimensions) { dimension in
                LabeledContent(dimension.rawValue.capitalized) {
                    MenuPicker(dimension.rawValue.capitalized, selection: Binding(
                        get: { filter[dimension] ?? "" },
                        set: { value in
                            filter[dimension] = value.isEmpty ? nil : value
                            Task { await store.loadTokenAnalytics() }
                        }
                    ), options: [""] + (store.tokenAnalytics.options[dimension] ?? [])) { $0.isEmpty ? "Any" : $0 }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(14)
        .card(fill: Theme.surface)
    }
}

private struct CompareTable: View {
    let a: CohortFigures
    let b: CohortFigures
    let delta: CohortDelta

    private struct Row: Identifiable {
        let label: String
        let a: String
        let b: String
        let delta: String
        let better: Bool?
        var id: String { label }
    }

    private func count(_ value: Double?) -> String {
        guard let value else { return "—" }
        return value.formatted(.number.precision(.fractionLength(0...1)))
    }

    private func rate(_ value: Double?) -> String {
        guard let value else { return "—" }
        return value.formatted(.percent.precision(.fractionLength(1)))
    }

    private func cost(_ value: Double?) -> String {
        guard let value else { return "—" }
        return MetricsFormat.cost(value / 1_000_000)
    }

    private var rows: [Row] {
        var rows: [Row] = [
            Row(label: "Turns", a: "\(a.turns)", b: "\(b.turns)", delta: DeltaFormat.tokens(Double(delta.turns)), better: nil),
            Row(label: "LLM calls", a: "\(a.calls)", b: "\(b.calls)", delta: DeltaFormat.tokens(Double(delta.calls)), better: nil),
            Row(label: "Prompt / turn", a: count(a.tokensPerTurn.prompt), b: count(b.tokensPerTurn.prompt),
                delta: DeltaFormat.tokens(delta.tokensPerTurn.prompt), better: DeltaFormat.isImprovement(delta.tokensPerTurn.prompt)),
            Row(label: "Completion / turn", a: count(a.tokensPerTurn.completion), b: count(b.tokensPerTurn.completion),
                delta: DeltaFormat.tokens(delta.tokensPerTurn.completion), better: DeltaFormat.isImprovement(delta.tokensPerTurn.completion)),
            Row(label: "Cache read / turn", a: count(a.tokensPerTurn.cacheRead), b: count(b.tokensPerTurn.cacheRead),
                delta: DeltaFormat.tokens(delta.tokensPerTurn.cacheRead), better: DeltaFormat.isImprovement(delta.tokensPerTurn.cacheRead, lowerIsBetter: false)),
            Row(label: "Cache write / turn", a: count(a.tokensPerTurn.cacheWrite), b: count(b.tokensPerTurn.cacheWrite),
                delta: DeltaFormat.tokens(delta.tokensPerTurn.cacheWrite), better: nil),
            Row(label: "Cache hit rate", a: rate(a.cacheHitRate), b: rate(b.cacheHitRate),
                delta: DeltaFormat.points(delta.cacheHitRate), better: DeltaFormat.isImprovement(delta.cacheHitRate, lowerIsBetter: false)),
            Row(label: "Cost / turn", a: cost(a.costPerTurnMicroUsd), b: cost(b.costPerTurnMicroUsd),
                delta: DeltaFormat.microUsd(delta.costPerTurnMicroUsd), better: DeltaFormat.isImprovement(delta.costPerTurnMicroUsd)),
            Row(label: "Latency p50", a: MetricsFormat.duration(a.latencyP50Ms), b: MetricsFormat.duration(b.latencyP50Ms),
                delta: DeltaFormat.milliseconds(delta.latencyP50Ms), better: DeltaFormat.isImprovement(delta.latencyP50Ms)),
            Row(label: "Latency p95", a: MetricsFormat.duration(a.latencyP95Ms), b: MetricsFormat.duration(b.latencyP95Ms),
                delta: DeltaFormat.milliseconds(delta.latencyP95Ms), better: DeltaFormat.isImprovement(delta.latencyP95Ms)),
            Row(label: "LLM iterations / turn", a: count(a.llmIterationsPerTurn), b: count(b.llmIterationsPerTurn),
                delta: DeltaFormat.decimal(delta.llmIterationsPerTurn), better: DeltaFormat.isImprovement(delta.llmIterationsPerTurn)),
            Row(label: "Tool calls / turn", a: count(a.toolCallsPerTurn), b: count(b.toolCallsPerTurn),
                delta: DeltaFormat.decimal(delta.toolCallsPerTurn), better: DeltaFormat.isImprovement(delta.toolCallsPerTurn)),
            Row(label: "Failure rate", a: rate(a.failureRate), b: rate(b.failureRate),
                delta: DeltaFormat.points(delta.failureRate), better: DeltaFormat.isImprovement(delta.failureRate)),
        ]
        for part in PromptPart.allCases {
            let key = part.rawValue
            guard a.meanPromptBreakdown[key] != nil || b.meanPromptBreakdown[key] != nil else { continue }
            let change = delta.meanPromptBreakdown[key] ?? nil
            rows.append(Row(
                label: "\(part.label) / call",
                a: count(a.meanPromptBreakdown[key]),
                b: count(b.meanPromptBreakdown[key]),
                delta: DeltaFormat.tokens(change),
                better: DeltaFormat.isImprovement(change)
            ))
        }
        return rows
    }

    var body: some View {
        Grid(alignment: .leading, horizontalSpacing: 24, verticalSpacing: 8) {
            GridRow {
                SectionTitle(text: "Figure", size: .panel)
                SectionTitle(text: "A", size: .panel)
                SectionTitle(text: "B", size: .panel)
                SectionTitle(text: "B − A", size: .panel)
            }
            Divider()
            ForEach(rows) { row in
                GridRow {
                    Text(row.label).font(.system(size: Theme.secondary))
                    Text(row.a).monospacedDigit()
                    Text(row.b).monospacedDigit()
                    Text(row.delta)
                        .monospacedDigit()
                        .foregroundStyle(row.better.map { $0 ? Theme.success : Theme.danger } ?? Theme.text)
                }
            }
        }
        .font(.system(size: Theme.secondary, design: .monospaced))
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(fill: Theme.surface)
    }
}
