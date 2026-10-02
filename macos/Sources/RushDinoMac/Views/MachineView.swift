import RushDinoCore
import SwiftUI

/// Host load, memory, disk, the heaviest processes, and cache folders the
/// operator can empty, plus whole-disk usage. The agent reviews the same
/// data on request.
struct MachineView: View {
    @Bindable var store: AppStore
    @State private var pendingClean: CleanupTarget?
    @State private var section: Section = .overview
    @Environment(\.workspaceContentWidth) private var contentWidth

    enum Section: String, CaseIterable, Identifiable {
        case overview = "Overview"
        case disk = "Disk Usage"
        var id: String { rawValue }
    }

    private let tiles = [GridItem(.adaptive(minimum: 220), spacing: 12)]

    private var compact: Bool { contentWidth < 560 }

    var body: some View {
        VStack(spacing: 0) {
            if let error = store.machineError {
                ErrorBanner(message: error) { store.machineError = nil }
            }
            toolbar
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    if section == .disk {
                        DiskUsageView(store: store)
                    } else if let status = store.machineStatus {
                        LazyVGrid(columns: tiles, spacing: 12) {
                            cpuTile(status.host)
                            memoryTile(status.memory)
                            diskTile(status.disk)
                        }
                        if compact {
                            VStack(alignment: .leading, spacing: 12) {
                                processLists(status)
                            }
                        } else {
                            HStack(alignment: .top, spacing: 16) {
                                processLists(status)
                            }
                        }
                        cleanup(status)
                    } else if store.machineLoading {
                        DinoLoader(label: "Measuring the computer…")
                    }
                }
                .padding(.horizontal, 32)
                .padding(.top, 12)
                .padding(.bottom, 84)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .task { await store.loadMachineStatus() }
        .confirmationDialog(
            "Empty \(pendingClean?.label ?? "this folder")?",
            isPresented: Binding(
                get: { pendingClean != nil },
                set: { if !$0 { pendingClean = nil } }
            ),
            titleVisibility: .visible,
            presenting: pendingClean
        ) { target in
            Button("Delete \(Bytes.format(target.sizeBytes))", role: .destructive) {
                Task { await store.cleanMachineTarget(target.id) }
            }
        } message: { target in
            Text("Everything inside \(target.path) is deleted permanently. \(target.description)")
        }
    }

    private var toolbar: some View {
        Group {
            if compact {
                HStack(spacing: 8) {
                    MenuPicker("Machine section", selection: $section, options: Section.allCases, title: \.rawValue)
                        .controlSize(.small)
                    Spacer()
                    reviewButton.labelStyle(.iconOnly).help("Ask Agent to Review")
                    refreshButton
                }
            } else {
                HStack(spacing: 10) {
                    SegmentedControl("Machine section", selection: $section, title: \.rawValue)
                        .controlSize(.small)
                        .fixedSize()
                    Spacer()
                    if let collectedMeta { collectedMeta }
                    reviewButton
                    refreshButton
                }
            }
        }
        .padding(.horizontal, 24)
        .padding(.vertical, 8)
    }

    private var collectedMeta: Meta? {
        guard let collected = store.machineStatus?.collectedAt else { return nil }
        return Meta(text: "measured \(collected.prefix(19).replacingOccurrences(of: "T", with: " "))")
    }

    private var reviewButton: some View {
        Button {
            store.askInMainChat(AppStore.machineReviewPrompt)
        } label: {
            Label("Ask Agent to Review", icon: .sparkle)
        }
        .disabled(store.machineStatus == nil)
    }

    private var refreshButton: some View {
        Button {
            Task { await store.loadMachineStatus() }
        } label: {
            if store.machineLoading {
                ProgressView().controlSize(.mini)
            } else {
                AppIcon(.refresh)
            }
        }
        .buttonStyle(.icon)
        .disabled(store.machineLoading)
        .hoverHint("Measure again")
        .accessibilityLabel("Measure again")
    }

    @ViewBuilder
    private func processLists(_ status: MachineStatus) -> some View {
        ProcessList(title: "Top CPU", processes: status.processes.topCpu, amount: { $0.cpuPercent }) {
            String(format: "%.1f%%", $0.cpuPercent)
        }
        ProcessList(title: "Top memory", processes: status.processes.topMemory, amount: { Double($0.memoryBytes) }) {
            Bytes.format($0.memoryBytes)
        }
    }

    private func cpuTile(_ host: MachineHost) -> some View {
        let load = host.loadPerCore
        return GaugeTile(
            title: "CPU load",
            icon: .chip,
            value: load.map { "\(Int(($0 * 100).rounded()))%" } ?? "–",
            detail: host.loadAverage.map { String(format: "1m %.1f · 5m %.1f on %d cores", $0[0], $0[1], host.cores) }
                ?? "\(host.cores) cores",
            fraction: load
        )
    }

    private func memoryTile(_ memory: MachineMemory?) -> some View {
        GaugeTile(
            title: "Memory",
            icon: .memory,
            value: memory.map { Bytes.format($0.usedBytes) } ?? "–",
            detail: memory.map { "of \(Bytes.format($0.totalBytes)) in use" } ?? "unavailable",
            fraction: memory?.fraction
        )
    }

    private func diskTile(_ disk: MachineDisk?) -> some View {
        GaugeTile(
            title: "Disk",
            icon: .disk,
            value: disk.map { "\(Bytes.format($0.availableBytes)) free" } ?? "–",
            detail: disk.map { "of \(Bytes.format($0.totalBytes))" } ?? "unavailable",
            fraction: disk?.usedFraction
        )
    }

    private func cleanup(_ status: MachineStatus) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                SectionTitle(text: "Cleanup")
                Meta(text: "\(Bytes.format(status.reclaimableBytes)) in regenerable caches")
            }
            if let result = store.lastCleanup {
                Meta(text: cleanupSummary(result))
            }
            VStack(spacing: 0) {
                ForEach(Array(status.cleanupTargets.enumerated()), id: \.element.id) { index, target in
                    if index > 0 { Rectangle().fill(Theme.border).frame(height: 1) }
                    CleanupRow(
                        target: target,
                        cleaning: store.cleaningTargetID == target.id,
                        busy: store.cleaningTargetID != nil,
                        clean: { pendingClean = target }
                    )
                }
            }
            .card(fill: Theme.surface)
        }
    }

    private func cleanupSummary(_ result: CleanupResult) -> String {
        var summary = "Last cleanup freed \(Bytes.format(result.freedBytes)) from \(result.removedEntries) items"
        if result.failedEntries > 0 {
            summary += "; \(result.failedEntries) could not be removed"
            if let first = result.errors.first { summary += " (\(first.name): \(first.message))" }
        }
        return summary
    }
}

enum Bytes {
    static func format(_ bytes: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
    }
}

private struct GaugeTile: View {
    let title: String
    let icon: AppIcon.Name
    let value: String
    let detail: String
    let fraction: Double?

    private var tone: Tone {
        switch fraction ?? 0 {
        case ..<0.7: .success
        case ..<0.9: .attention
        default: .danger
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                AppIcon(icon).foregroundStyle(Theme.icon)
                SectionTitle(text: title, size: .panel)
            }
            Text(value)
                .font(.system(size: 25, weight: .semibold, design: .rounded))
                .monospacedDigit()
                .lineLimit(1)
                .minimumScaleFactor(0.6)
            if let fraction {
                Meter(value: fraction, tone: tone)
            }
            Meta(text: detail).lineLimit(1)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, 4)
    }
}

private struct ProcessList: View {
    let title: String
    let processes: [MachineProcess]
    let amount: (MachineProcess) -> Double
    let value: (MachineProcess) -> String

    private var maxAmount: Double { max(processes.map(amount).max() ?? 0, 1) }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            SectionTitle(text: title, size: .panel)
            ForEach(processes) { process in
                HStack(spacing: 12) {
                    Text(process.name)
                        .font(.system(size: Theme.secondary))
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .help("pid \(process.pid)")
                    MiniTrack(value: amount(process) / maxAmount)
                        .frame(width: 84, height: 4)
                    Text(value(process))
                        .font(.system(size: Theme.secondary, design: .monospaced))
                        .foregroundStyle(Theme.textMuted)
                        .frame(width: 72, alignment: .trailing)
                }
                .frame(height: 28)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, 4)
    }
}

private struct MiniTrack: View {
    let value: Double

    var body: some View {
        GeometryReader { geometry in
            ZStack(alignment: .leading) {
                Capsule().fill(Theme.selection)
                Capsule().fill(Theme.icon.opacity(0.75))
                    .frame(width: geometry.size.width * min(max(value, 0), 1))
            }
        }
    }
}

private struct CleanupRow: View {
    let target: CleanupTarget
    let cleaning: Bool
    let busy: Bool
    let clean: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 8) {
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 8) {
                            Text(target.label).font(.system(size: Theme.body))
                            targetSize
                            targetStatusBadge
                        }
                        VStack(alignment: .leading, spacing: 4) {
                            Text(target.label)
                                .font(.system(size: Theme.body))
                                .lineLimit(2)
                            HStack(spacing: 8) {
                                targetSize
                                targetStatusBadge
                            }
                        }
                    }
                }
                Text(target.description)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                if let reason = target.reason, target.state != "ok" {
                    Meta(text: reason).lineLimit(2)
                }
                if !target.largest.isEmpty {
                    Meta(text: target.largest.map { "\($0.name) \(Bytes.format($0.sizeBytes))" }.joined(separator: " · "))
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
                Meta(text: target.path).textSelection(.enabled)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if cleaning {
                ProgressView().controlSize(.small)
            } else {
                Button("Clean", action: clean)
                    .controlSize(.small)
                    .disabled(busy || !target.cleanable)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
    }

    private var targetSize: some View {
        Text(Bytes.format(target.sizeBytes))
            .font(.system(size: Theme.secondary, design: .monospaced))
            .foregroundStyle(target.sizeBytes > 1 << 30 ? Theme.attention : Theme.textMuted)
    }

    @ViewBuilder
    private var targetStatusBadge: some View {
        switch target.state {
        case "missing": StatusBadge(text: "Not present", tone: .neutral)
        case "unreadable": StatusBadge(text: "No access", tone: .danger)
        case "partial": StatusBadge(text: "At least", tone: .attention)
        default: EmptyView()
        }
    }
}
