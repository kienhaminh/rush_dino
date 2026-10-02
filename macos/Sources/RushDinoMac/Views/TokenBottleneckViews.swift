import RushDinoCore
import SwiftUI

/// Rankings of where tokens go; each item opens its trace in the trace panel.
struct BottlenecksPane: View {
    @Bindable var store: AppStore

    var body: some View {
        if let ranked = store.tokenAnalytics.bottlenecks {
            VStack(alignment: .leading, spacing: 16) {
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
                    Meta(text: ranked.skills.note)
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
        VStack(alignment: .leading, spacing: 8) {
            SectionTitle(text: title)
            if empty {
                Meta(text: "Nothing ranked in this range.")
            } else {
                content
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(16)
        .card(fill: Theme.surface)
    }
}

private struct RankedRow: View {
    let title: String
    let detail: String
    let traceID: String?
    let open: @MainActor (String) -> Void

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.system(size: Theme.secondary, weight: .medium))
                Meta(text: detail).lineLimit(2)
            }
            Spacer()
            if let traceID {
                Button {
                    open(traceID)
                } label: {
                    AppIcon(.trace)
                }
                .buttonStyle(.icon)
                .hoverHint("Open trace")
                .accessibilityLabel("Open trace")
            }
        }
    }
}

/// A conversation's Epoch history and the diff of two of its Epochs.
struct EpochsPane: View {
    @Bindable var store: AppStore
    @Environment(\.workspaceContentWidth) private var contentWidth
    private var narrow: Bool { contentWidth < 684 }

    private var analytics: TokenAnalytics { store.tokenAnalytics }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            (narrow ? AnyLayout(VStackLayout(alignment: .leading, spacing: 12)) : AnyLayout(HStackLayout(spacing: 12))) {
                HStack(spacing: 8) {
                    Text("Conversation").foregroundStyle(Theme.textMuted)
                    MenuPicker("Conversation", selection: Binding(
                        get: { analytics.epochConversationID },
                        set: { value in
                            analytics.epochConversationID = value
                            analytics.epochA = nil
                            analytics.epochB = nil
                            Task { await store.loadTokenAnalytics() }
                        }
                    ), options: [AppStore.defaultDesktopConversationID]
                        + store.conversations.map(\.id).filter { $0 != AppStore.defaultDesktopConversationID }) { id in
                        id == AppStore.defaultDesktopConversationID
                            ? "Desktop" : store.conversations.first { $0.id == id }?.title ?? id
                    }
                    .frame(maxWidth: 320)
                }
                epochPicker("A", selection: Binding(get: { analytics.epochA }, set: { analytics.epochA = $0 }))
                epochPicker("B", selection: Binding(get: { analytics.epochB }, set: { analytics.epochB = $0 }))
            }
            if let latest = analytics.latestEpochDiff {
                Meta(text: "Conversations pick up saved changes automatically.")
                EpochDiffCard(diff: latest, title: "Latest saved changes")
            }
            RankedSection(title: "Change history", empty: analytics.epochs.isEmpty) {
                ForEach(Array(analytics.epochs.enumerated().reversed()), id: \.offset) { index, epoch in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(index == 0 ? "Initial snapshot" : "Updated snapshot")
                                .font(.system(size: Theme.secondary, weight: .medium))
                            Meta(text: "\(MetricsFormat.compact(epoch.staticTokens)) prompt tokens · \(epoch.skills) skills · \(epoch.agents) agents · \(epoch.boundAt)")
                        }
                        Spacer()
                        if index > 0 {
                            Button("View changes") {
                                analytics.epochA = analytics.epochs[index - 1].epochId
                                analytics.epochB = epoch.epochId
                                Task { await store.loadTokenAnalytics() }
                            }
                            .controlSize(.small)
                        }
                    }
                }
            }
            if let diff = analytics.epochDiff {
                EpochDiffCard(diff: diff, title: "Selected change")
            }
        }
    }

    private func epochPicker(_ label: String, selection: Binding<String?>) -> some View {
        HStack(spacing: 8) {
            Text(label).foregroundStyle(Theme.textMuted)
            MenuPicker(label, selection: Binding(
                get: { selection.wrappedValue ?? "" },
                set: { value in
                    selection.wrappedValue = value.isEmpty ? nil : value
                    Task { await store.loadTokenAnalytics() }
                }
            ), options: analytics.epochs.map(\.epochId)) { $0.isEmpty ? "Choose" : String($0.suffix(8)) }
            .fixedSize()
        }
    }
}

private struct EpochDiffCard: View {
    let diff: EpochDiffResponse
    let title: String

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            SectionTitle(text: title)
            if diff.empty {
                Meta(text: "No changes between these snapshots.")
            }
            Meta(text: "Static prompt \(diff.staticTokens.a) → \(diff.staticTokens.b) tokens (\(DeltaFormat.tokens(Double(diff.staticTokens.delta)))) · "
                + (diff.toolDigestChanged ? "tool set changed" : "tool set unchanged"))
            if let measured = diff.measured {
                Meta(text: "Measured prompt / call \(DeltaFormat.tokens(measured.promptTokensPerCall.delta)) · "
                    + "prompt / turn \(DeltaFormat.tokens(measured.delta.tokensPerTurn.prompt)) · "
                    + "cost / turn \(DeltaFormat.microUsd(measured.delta.costPerTurnMicroUsd))")
            }
            names("Skills", diff.skills)
            names("Agents", diff.agents)
            ForEach(diff.layers.filter(\.changed)) { layer in
                VStack(alignment: .leading, spacing: 2) {
                    Text("\(layer.layer): \(layer.tokensA) → \(layer.tokensB) tokens")
                        .font(.system(size: Theme.secondary, weight: .medium))
                    ForEach(Array(layer.removedLines.enumerated()), id: \.offset) { line in
                        Text("− " + line.element).foregroundStyle(Theme.danger)
                    }
                    ForEach(Array(layer.addedLines.enumerated()), id: \.offset) { line in
                        Text("+ " + line.element).foregroundStyle(Theme.success)
                    }
                }
                .font(.system(size: Theme.micro, design: .monospaced))
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(16)
        .card(fill: Theme.surface)
        .textSelection(.enabled)
    }

    @ViewBuilder
    private func names(_ title: String, _ diff: NamedDiff) -> some View {
        let lines: [String] = diff.added.map { "+ \($0.name) (\($0.tokens) tokens)" }
            + diff.removed.map { "− \($0.name) (\($0.tokens) tokens)" }
            + diff.changed.map { "~ \($0.name) (\(DeltaFormat.tokens(Double($0.delta))) tokens)" }
        if !lines.isEmpty {
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.system(size: Theme.secondary, weight: .medium))
                ForEach(lines, id: \.self) { Meta(text: $0) }
            }
        }
    }
}
