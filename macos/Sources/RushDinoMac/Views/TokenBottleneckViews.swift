import RushDinoCore
import SwiftUI

/// Rankings of where tokens go; each item opens its trace in the trace panel.
struct BottlenecksPane: View {
    @Bindable var store: AppStore

    var body: some View {
        if let ranked = store.tokenAnalytics.bottlenecks {
            VStack(alignment: .leading, spacing: 0) {
                RankedSection(title: "Prompt parts", empty: ranked.promptParts.isEmpty) {
                    ForEach(ranked.promptParts) { item in
                        RankedRow(
                            title: item.within.map { "\(item.part) (in \($0))" } ?? item.part,
                            detail: "\(MetricsFormat.compact(item.tokens)) tokens · \(share(item.share)) of prompt",
                            traceID: item.traceIds.first,
                            open: store.openMetricsTrace
                        )
                    }
                }
                RankedSection(title: "Tools", empty: ranked.tools.isEmpty) {
                    ForEach(ranked.tools) { item in
                        RankedRow(
                            title: item.name,
                            detail: "\(item.calls) calls · \(MetricsFormat.compact(item.resultTokens)) result tokens "
                                + "(mean \(MetricsFormat.compact(Int(item.meanResultTokens)))) · "
                                + "\(MetricsFormat.compact(item.carriedTokens)) re-sent later",
                            traceID: item.traceIds.first,
                            open: store.openMetricsTrace
                        )
                    }
                }
                RankedSection(title: "Skills", empty: ranked.skills.items.isEmpty) {
                    RankedNote(text: ranked.skills.note)
                    ForEach(ranked.skills.items) { item in
                        RankedRow(
                            title: item.name,
                            detail: "index \(item.indexEntryTokens) × calls = \(MetricsFormat.compact(item.indexTokens)) · "
                                + "\(item.reads) reads, \(MetricsFormat.compact(item.readTokens)) tokens · turn "
                                + "\(turnTokens(item.meanTurnTokensWithRead)) with vs \(turnTokens(item.meanTurnTokensWithoutRead)) without",
                            traceID: item.traceIds.first,
                            open: store.openMetricsTrace
                        )
                    }
                }
                RankedSection(title: "Cache breaks", empty: ranked.cacheBreaks.isEmpty) {
                    ForEach(ranked.cacheBreaks) { item in
                        RankedRow(
                            title: item.conversationId + (item.agentId.map { " · \($0)" } ?? ""),
                            detail: "\(item.breaks) prefix changes · \(MetricsFormat.compact(item.cacheWriteTokensAfter)) cache-write tokens after",
                            traceID: item.traceIds.first,
                            open: store.openMetricsTrace
                        )
                    }
                }
                RankedSection(title: "Loops", empty: ranked.loops.isEmpty) {
                    ForEach(ranked.loops) { item in
                        RankedRow(
                            title: item.conversationId ?? item.agentId ?? item.traceId,
                            detail: "\(item.llmCalls) LLM calls · \(item.toolCalls) tool calls · "
                                + "\(MetricsFormat.compact(item.totalTokens)) tokens",
                            traceID: item.traceId,
                            open: store.openMetricsTrace
                        )
                    }
                }
            }
        }
    }

    private func share(_ value: Double?) -> String {
        value?.formatted(.percent.precision(.fractionLength(1))) ?? "—"
    }

    private func turnTokens(_ value: Double?) -> String {
        value.map { MetricsFormat.compact(Int($0.rounded())) } ?? "—"
    }
}

private struct RankedSection<Content: View>: View {
    let title: String
    let empty: Bool
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionHeading(title: title)
            if empty {
                Rectangle().fill(Theme.border).frame(height: 1)
                Text("Nothing ranked in this range.")
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.textSubtle)
                    .padding(.vertical, 11)
            } else {
                content
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.bottom, 28)
    }
}

private struct RankedNote: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: 12))
            .foregroundStyle(Theme.textSubtle)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.bottom, 6)
    }
}

private struct RankedRow: View {
    let title: String
    let detail: String
    let traceID: String?
    let open: @MainActor (String) -> Void

    var body: some View {
        VStack(spacing: 0) {
            Rectangle().fill(Theme.border).frame(height: 1)
            HStack(alignment: .top, spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(.system(size: Theme.secondary, weight: .medium))
                    Text(detail)
                        .font(.system(size: 12))
                        .lineSpacing(1)
                        .foregroundStyle(Theme.textSubtle)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 8)
                if let traceID {
                    Button {
                        open(traceID)
                    } label: {
                        Image(systemName: "point.3.connected.trianglepath.dotted")
                    }
                    .buttonStyle(.icon)
                    .controlSize(.small)
                    .hoverHint("Open trace")
                }
            }
            .padding(.vertical, 11)
        }
    }
}

/// A conversation's Epoch history and the diff of two of its Epochs.
struct EpochsPane: View {
    @Bindable var store: AppStore

    private var analytics: TokenAnalytics { store.tokenAnalytics }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 12) {
                HStack(spacing: 8) {
                    Text("Conversation").foregroundStyle(Theme.textSubtle)
                    SelectField(label: "Conversation", selection: Binding(
                        get: { analytics.epochConversationID },
                        set: { value in
                            analytics.epochConversationID = value
                            analytics.epochA = nil
                            analytics.epochB = nil
                            Task { await store.loadTokenAnalytics() }
                        }
                    ), options: [AppStore.defaultDesktopConversationID]
                        + store.conversations.map(\.id).filter { $0 != AppStore.defaultDesktopConversationID }, title: { id in
                        id == AppStore.defaultDesktopConversationID
                            ? "Desktop" : store.conversations.first { $0.id == id }?.title ?? id
                    }, width: 220)
                }
                epochPicker("A", selection: Binding(get: { analytics.epochA }, set: { analytics.epochA = $0 }))
                epochPicker("B", selection: Binding(get: { analytics.epochB }, set: { analytics.epochB = $0 }))
            }
            .font(.system(size: 12.5))
            .padding(.bottom, 20)
            RankedSection(title: "Epoch history", empty: analytics.epochs.isEmpty) {
                ForEach(analytics.epochs) { epoch in
                    VStack(spacing: 0) {
                        Rectangle().fill(Theme.border).frame(height: 1)
                        HStack(alignment: .firstTextBaseline, spacing: 14) {
                            Text(epoch.epochId).font(.system(size: 12.5, design: .monospaced))
                            Spacer(minLength: 8)
                            Text("\(MetricsFormat.compact(epoch.staticTokens)) static tokens · \(epoch.skills) skills · \(epoch.agents) agents · bound \(epoch.boundAt)")
                                .font(.system(size: 12.5))
                                .foregroundStyle(Theme.textSubtle)
                                .multilineTextAlignment(.trailing)
                        }
                        .padding(.vertical, 9)
                    }
                }
            }
            if let diff = analytics.epochDiff {
                EpochDiffBlock(diff: diff)
            }
        }
    }

    private func epochPicker(_ label: String, selection: Binding<String?>) -> some View {
        HStack(spacing: 8) {
            Text(label).foregroundStyle(Theme.textSubtle)
            SelectField(label: label, selection: Binding(
                get: { selection.wrappedValue ?? "" },
                set: { value in
                    selection.wrappedValue = value.isEmpty ? nil : value
                    Task { await store.loadTokenAnalytics() }
                }
            ), options: analytics.epochs.map(\.epochId), title: { $0.isEmpty ? "Choose" : String($0.suffix(8)) })
        }
    }
}

private struct EpochDiffBlock: View {
    let diff: EpochDiffResponse

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(diff.empty ? "No changes" : "Changes").font(.system(size: Theme.secondary, weight: .semibold))
            note("Static prompt \(diff.staticTokens.a) → \(diff.staticTokens.b) tokens (\(DeltaFormat.tokens(Double(diff.staticTokens.delta)))) · "
                + (diff.toolDigestChanged ? "tool set changed" : "tool set unchanged"))
            if let measured = diff.measured {
                note("Measured prompt / call \(DeltaFormat.tokens(measured.promptTokensPerCall.delta)) · "
                    + "prompt / turn \(DeltaFormat.tokens(measured.delta.tokensPerTurn.prompt)) · "
                    + "cost / turn \(DeltaFormat.microUsd(measured.delta.costPerTurnMicroUsd))")
            }
            names("Skills", diff.skills)
            names("Agents", diff.agents)
            ForEach(diff.layers.filter(\.changed)) { layer in
                VStack(alignment: .leading, spacing: 1) {
                    Text("\(layer.layer): \(layer.tokensA) → \(layer.tokensB) tokens")
                        .font(.system(size: Theme.secondary, weight: .medium))
                        .foregroundStyle(Theme.text)
                    ForEach(Array(layer.removedLines.enumerated()), id: \.offset) { line in
                        Text("− " + line.element).foregroundStyle(Theme.danger)
                    }
                    ForEach(Array(layer.addedLines.enumerated()), id: \.offset) { line in
                        Text("+ " + line.element).foregroundStyle(Tone.success.text)
                    }
                }
                .font(.system(size: 12, design: .monospaced))
                .lineSpacing(2)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.top, 8)
    }

    private func note(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 12))
            .lineSpacing(2)
            .foregroundStyle(Theme.textSubtle)
            .fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder
    private func names(_ title: String, _ diff: NamedDiff) -> some View {
        let lines: [String] = diff.added.map { "+ \($0.name) (\($0.tokens) tokens)" }
            + diff.removed.map { "− \($0.name) (\($0.tokens) tokens)" }
            + diff.changed.map { "~ \($0.name) (\(DeltaFormat.tokens(Double($0.delta))) tokens)" }
        if !lines.isEmpty {
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.system(size: Theme.secondary, weight: .medium))
                ForEach(lines, id: \.self) { note($0) }
            }
        }
    }
}
