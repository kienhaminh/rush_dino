import Charts
import RushDinoCore
import SwiftUI

/// The selected token analytics section of the Metrics screen.
struct TokenAnalyticsPane: View {
    @Bindable var store: AppStore

    private var analytics: TokenAnalytics { store.tokenAnalytics }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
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

    static func color(_ part: PromptPart) -> Color {
        switch part {
        case .l1Static: Theme.Series.green
        case .l2Slow: Theme.Series.sky
        case .l3Fast: Theme.Series.purple
        case .toolDefinitions: Theme.Series.amber
        case .history: Theme.Series.teal
        case .ephemeralContext: Theme.Series.indigo
        case .toolResults: Theme.Series.pink
        case .unattributed: Theme.Series.grey
        }
    }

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
                return Segment(group: Self.groupLabel(group.key), part: part, tokens: tokens)
            }
        }
    }

    private var groupTotals: [Double] {
        Dictionary(grouping: segments, by: \.group).values.map { $0.reduce(0) { $0 + $1.tokens } }
    }

    private var partTotals: [(PromptPart, Double)] {
        PromptPart.allCases.map { part in (part, segments.filter { $0.part == part }.reduce(0) { $0 + $1.tokens }) }
    }

    /// Day keys read "25 Sep"; agent and model keys stay as they are.
    private static func groupLabel(_ key: String?) -> String {
        guard let key else { return "main" }
        let parser = DateFormatter()
        parser.locale = Locale(identifier: "en_US_POSIX")
        parser.dateFormat = "yyyy-MM-dd"
        guard let date = parser.date(from: String(key.prefix(10))), key.count <= 10 else { return key }
        return date.formatted(.dateTime.day().month(.abbreviated))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("Prompt breakdown").font(.system(size: Theme.secondary, weight: .semibold))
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
            .frame(minHeight: 28)
            .padding(.bottom, 10)
            if segments.isEmpty {
                Text("No LLM calls with a prompt breakdown in this range.")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textSubtle)
            } else {
                WeightedColumns(weights: [1.7, 1], spacing: 36) {
                    chart
                    totals
                }
                Text("Estimated tokens scaled to provider-reported prompt tokens; skill and agent indexes sit inside L2 slow.")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textSubtle)
                    .padding(.top, 14)
            }
        }
    }

    private var chart: some View {
        let parts = PromptPart.allCases
        return VStack(alignment: .leading, spacing: 0) {
            ChartLegend(items: parts.prefix(4).map { ($0.label, Self.color($0)) })
            ChartLegend(items: parts.dropFirst(4).map { ($0.label, Self.color($0)) })
            Chart(segments) { segment in
                BarMark(x: .value("Group", segment.group), y: .value("Tokens", segment.tokens), width: .ratio(0.55))
                    .foregroundStyle(by: .value("Part", segment.part.label))
            }
            .chartForegroundStyleScale(domain: parts.map(\.label), range: parts.map(Self.color))
            .quietChartAxes(yMax: ChartScale.nice(groupTotals.max() ?? 1), valueFormat: { MetricsFormat.compact(Int($0)) })
            .chartXAxis {
                AxisMarks { _ in
                    AxisValueLabel().font(.system(size: 10.5)).foregroundStyle(Theme.textSubtle)
                }
            }
            .frame(height: 330)
        }
    }

    private var totals: some View {
        let all = max(partTotals.reduce(0) { $0 + $1.1 }, 1)
        return VStack(alignment: .leading, spacing: 0) {
            SectionHeading(title: "Totals")
            ForEach(partTotals, id: \.0) { part, tokens in
                HStack(spacing: 10) {
                    RoundedRectangle(cornerRadius: 2).fill(Self.color(part)).frame(width: 9, height: 9)
                    Text(part.label).lineLimit(1)
                    Spacer(minLength: 8)
                    Text(MetricsFormat.compact(Int(tokens)))
                        .fontWeight(.medium)
                        .monospacedDigit()
                        .foregroundStyle(Theme.text)
                    Text((tokens / all).formatted(.percent.precision(.fractionLength(1))))
                        .font(.system(size: 12))
                        .monospacedDigit()
                        .foregroundStyle(Theme.textSubtle)
                        .frame(minWidth: 48, alignment: .trailing)
                }
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
                .frame(minHeight: 28)
            }
        }
    }
}

/// Cohort A and B side by side with B − A.
struct ComparePane: View {
    @Bindable var store: AppStore

    private var analytics: TokenAnalytics { store.tokenAnalytics }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Columns(spacing: 44) {
                CohortPicker(title: "Cohort A", store: store, filter: Binding(
                    get: { analytics.cohortA }, set: { analytics.cohortA = $0 }
                ))
                CohortPicker(title: "Cohort B", store: store, filter: Binding(
                    get: { analytics.cohortB }, set: { analytics.cohortB = $0 }
                ))
            }
            if let comparison = analytics.comparison, let a = comparison.a?.figures,
               let b = comparison.b?.figures, let delta = comparison.delta {
                CompareTable(a: a, b: b, delta: delta)
                    .padding(.top, 30)
                if let through = comparison.rolledUpThrough {
                    Text("Days through \(through) come from daily rollups; latency there is approximate.")
                        .font(.system(size: 12))
                        .foregroundStyle(Theme.textSubtle)
                        .padding(.top, 14)
                }
            } else if analytics.cohortA == CohortFilter(), analytics.cohortB == CohortFilter() {
                Text("Choose at least one filter for cohort A or B to compare them.")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textSubtle)
                    .padding(.top, 28)
            }
        }
    }
}

private struct CohortPicker: View {
    let title: String
    @Bindable var store: AppStore
    @Binding var filter: CohortFilter

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionHeading(title: title)
            ForEach(TokenAnalytics.cohortDimensions) { dimension in
                HStack(spacing: 12) {
                    Text(dimension.rawValue.capitalized)
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                    Spacer(minLength: 8)
                    SelectField(label: dimension.rawValue.capitalized, selection: Binding(
                        get: { filter[dimension] ?? "" },
                        set: { value in
                            filter[dimension] = value.isEmpty ? nil : value
                            Task { await store.loadTokenAnalytics() }
                        }
                    ), options: [""] + (store.tokenAnalytics.options[dimension] ?? []), title: { $0.isEmpty ? "Any" : $0 }, width: 200)
                }
                .frame(minHeight: 36)
            }
        }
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
        Grid(alignment: .leading, horizontalSpacing: 20, verticalSpacing: 0) {
            GridRow {
                Text("Figure").frame(maxWidth: .infinity, alignment: .leading)
                Text("A").gridColumnAlignment(.trailing)
                Text("B").gridColumnAlignment(.trailing)
                Text("B − A").gridColumnAlignment(.trailing)
            }
            .font(.system(size: 11.5))
            .foregroundStyle(Theme.textSubtle)
            .frame(minHeight: 28)
            ForEach(rows) { row in
                Rectangle().fill(Theme.border).frame(height: 1).gridCellUnsizedAxes(.horizontal)
                GridRow {
                    Text(row.label).font(.system(size: Theme.secondary))
                    Text(row.a)
                    Text(row.b)
                    Text(row.delta)
                        .foregroundStyle(row.better.map { $0 ? Tone.success.text : Theme.danger } ?? Theme.text)
                }
                .font(.system(size: 12.5, design: .monospaced))
                .monospacedDigit()
                .frame(minHeight: 34)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
