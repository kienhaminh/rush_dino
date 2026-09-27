import RushDinoCore
import SwiftUI

/// Host load, memory, disk, the heaviest processes, and cache folders the
/// operator can empty, plus whole-disk usage. The agent reviews the same
/// data on request.
struct MachineView: View {
    @Bindable var store: AppStore
    @State private var pendingClean: CleanupTarget?
    @State private var section: Section = .overview

    enum Section: String, CaseIterable, Identifiable {
        case overview = "Overview"
        case disk = "Disk Usage"
        var id: String { rawValue }
    }

    private let tiles = [
        GridItem(.flexible(minimum: 0), spacing: 12),
        GridItem(.flexible(minimum: 0), spacing: 12),
        GridItem(.flexible(minimum: 0), spacing: 12),
    ]

    var body: some View {
        VStack(spacing: 0) {
            if let error = store.machineError {
                ErrorBanner(message: error) { store.machineError = nil }
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    header
                    Picker("Section", selection: $section) {
                        ForEach(Section.allCases) { Text($0.rawValue).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .frame(maxWidth: 320)
                    if section == .disk {
                        DiskUsageView(store: store)
                    } else if let status = store.machineStatus {
                        LazyVGrid(columns: tiles, spacing: 12) {
                            cpuTile(status.host)
                            memoryTile(status.memory)
                            diskTile(status.disk)
                        }
                        HStack(alignment: .top, spacing: 16) {
                            ProcessList(title: "Top CPU", processes: status.processes.topCpu) {
                                String(format: "%.1f%%", $0.cpuPercent)
                            }
                            ProcessList(title: "Top memory", processes: status.processes.topMemory) {
                                Bytes.format($0.memoryBytes)
                            }
                        }
                        cleanup(status)
                    } else if store.machineLoading {
                        HStack(spacing: 8) {
                            ProgressView().controlSize(.small)
                            Meta(text: "Measuring the computer…")
                        }
                    }
                }
                .padding(.horizontal, 32)
                .padding(.vertical, 16)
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

    private var header: some View {
        HStack(alignment: .center, spacing: 12) {
            PageTitle(text: Destination.machine.title)
            if let collected = store.machineStatus?.collectedAt {
                Meta(text: "measured \(collected.prefix(19).replacingOccurrences(of: "T", with: " "))")
            }
            Spacer()
            Button {
                store.askInDesktopChat(AppStore.machineReviewPrompt)
            } label: {
                Label("Ask Agent to Review", systemImage: "sparkles")
            }
            .disabled(store.machineStatus == nil)
            Button {
                Task { await store.loadMachineStatus() }
            } label: {
                if store.machineLoading {
                    ProgressView().controlSize(.mini)
                } else {
                    Image(systemName: "arrow.clockwise")
                }
            }
            .buttonStyle(.borderless)
            .disabled(store.machineLoading)
            .hoverHint("Measure again")
        }
    }

    private func cpuTile(_ host: MachineHost) -> some View {
        let load = host.loadPerCore
        return GaugeTile(
            title: "CPU load",
            symbol: "cpu",
            value: load.map { "\(Int(($0 * 100).rounded()))%" } ?? "–",
            detail: host.loadAverage.map { String(format: "1m %.1f · 5m %.1f on %d cores", $0[0], $0[1], host.cores) }
                ?? "\(host.cores) cores",
            fraction: load
        )
    }

    private func memoryTile(_ memory: MachineMemory?) -> some View {
        GaugeTile(
            title: "Memory",
            symbol: "memorychip",
            value: memory.map { Bytes.format($0.usedBytes) } ?? "–",
            detail: memory.map { "of \(Bytes.format($0.totalBytes)) in use" } ?? "unavailable",
            fraction: memory?.fraction
        )
    }

    private func diskTile(_ disk: MachineDisk?) -> some View {
        GaugeTile(
            title: "Disk",
            symbol: "internaldrive",
            value: disk.map { "\(Bytes.format($0.availableBytes)) free" } ?? "–",
            detail: disk.map { "of \(Bytes.format($0.totalBytes))" } ?? "unavailable",
            fraction: disk?.usedFraction
        )
    }

    private func cleanup(_ status: MachineStatus) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Eyebrow(text: "Cleanup")
                Meta(text: "\(Bytes.format(status.reclaimableBytes)) in regenerable caches")
            }
            if let result = store.lastCleanup {
                Meta(text: cleanupSummary(result))
            }
            ForEach(status.cleanupTargets) { target in
                CleanupRow(
                    target: target,
                    cleaning: store.cleaningTargetID == target.id,
                    busy: store.cleaningTargetID != nil,
                    clean: { pendingClean = target }
                )
            }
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
    let symbol: String
    let value: String
    let detail: String
    let fraction: Double?

    private var tint: Color {
        switch fraction ?? 0 {
        case ..<0.7: Theme.moss
        case ..<0.9: Theme.amber
        default: Theme.brick
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Image(systemName: symbol)
                    .font(.system(size: Theme.micro, weight: .semibold))
                    .foregroundStyle(tint)
                Eyebrow(text: title)
            }
            Text(value)
                .font(.system(size: 24, weight: .semibold, design: .rounded))
                .monospacedDigit()
                .lineLimit(1)
                .minimumScaleFactor(0.6)
            if let fraction {
                ProgressView(value: min(max(fraction, 0), 1))
                    .tint(tint)
            }
            Meta(text: detail).lineLimit(1)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(14)
        .card(fill: Theme.panel)
    }
}

private struct ProcessList: View {
    let title: String
    let processes: [MachineProcess]
    let value: (MachineProcess) -> String

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Eyebrow(text: title)
            ForEach(processes) { process in
                HStack(spacing: 8) {
                    Text(process.name)
                        .font(.system(size: Theme.secondary))
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .help("pid \(process.pid)")
                    Spacer(minLength: 8)
                    Text(value(process))
                        .font(.system(size: Theme.secondary, design: .monospaced))
                        .foregroundStyle(Theme.ash)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(14)
        .card(fill: Theme.panel)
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
                    Text(target.label).font(.system(size: Theme.body))
                    Text(Bytes.format(target.sizeBytes))
                        .font(.system(size: Theme.secondary, design: .monospaced))
                        .foregroundStyle(target.sizeBytes > 1 << 30 ? Theme.amber : Theme.ash)
                    switch target.state {
                    case "missing": PauseBadge(text: "Not present", tint: Theme.ash)
                    case "unreadable": PauseBadge(text: "No access", tint: Theme.brick)
                    case "partial": PauseBadge(text: "At least", tint: Theme.amber)
                    default: EmptyView()
                    }
                }
                Text(target.description)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.ash)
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
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .card()
    }
}
