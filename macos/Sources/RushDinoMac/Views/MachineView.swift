import RushDinoCore
import SwiftUI

/// Host load, memory, disk, the heaviest processes, and cache folders the
/// operator can empty, plus whole-disk usage. The agent reviews the same
/// data on request.
struct MachineView: View {
    @Bindable var store: AppStore
    @State private var pendingClean: CleanupTarget?
    @Environment(\.machinePreviewSection) private var previewSection
    @State private var section: Section = .overview
    @State private var didApplyPreviewSection = false

    enum Section: String, CaseIterable, Identifiable {
        case overview = "Overview"
        case disk = "Disk Usage"
        var id: String { rawValue }
    }

    var body: some View {
        PageScaffold(
            store: store, symbol: Destination.machine.symbol, title: Destination.machine.title,
            leading: {
                OpsTabs(label: "Section", selection: $section, options: Section.allCases, title: \.rawValue, height: RootView.headerControlHeight)
                    .padding(.leading, 4)
            },
            content: {
                VStack(spacing: 0) {
                    if let error = store.machineError {
                        ErrorBanner(message: error) { store.machineError = nil }
                    }
                    ScrollView {
                        VStack(alignment: .leading, spacing: 0) {
                            if section == .disk {
                                DiskUsageView(store: store)
                            } else {
                                overview
                            }
                        }
                        .padding(.horizontal, 28)
                        .padding(.top, 4)
                        .padding(.bottom, 24)
                    }
                }
            }
        )
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .task { await store.loadMachineStatus() }
        .onAppear {
            guard !didApplyPreviewSection else { return }
            didApplyPreviewSection = true
            if let previewSection { section = previewSection }
        }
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

    @ViewBuilder private var overview: some View {
        measureBar
        if let status = store.machineStatus {
            HStack(alignment: .top, spacing: 40) {
                cpuGauge(status.host)
                memoryGauge(status.memory)
                diskGauge(status.disk)
            }
            HStack(alignment: .top, spacing: 40) {
                ProcessList(title: "Top CPU", processes: status.processes.topCpu, format: {
                    String(format: "%.1f%%", $0.cpuPercent)
                }, weight: { $0.cpuPercent })
                ProcessList(title: "Top memory", processes: status.processes.topMemory, format: {
                    Bytes.format($0.memoryBytes)
                }, weight: { Double($0.memoryBytes) })
            }
            .padding(.top, 28)
            .padding(.bottom, 26)
            cleanup(status)
        } else if store.machineLoading {
            DinoLoader(label: "Measuring the computer…")
        }
    }

    private var measureBar: some View {
        HStack(spacing: 10) {
            if let collected = store.machineStatus?.collectedAt {
                Text(Self.measuredLine(collected))
                    .font(.system(size: 12, design: .monospaced))
                    .foregroundStyle(Theme.textSubtle)
            }
            Spacer(minLength: 0)
            Button {
                Task {
                    await store.startBackgroundAction(
                        prompt: AppStore.machineReviewPrompt,
                        title: "Review machine health",
                        kind: .machineReview
                    )
                }
            } label: {
                Label("Ask Agent to Review", systemImage: "sparkles")
            }
            .disabled(store.machineStatus == nil)
            Button {
                Task { await store.loadMachineStatus() }
            } label: {
                if store.machineLoading {
                    ProgressView().controlSize(.small)
                } else {
                    Image(systemName: "arrow.clockwise")
                }
            }
            .buttonStyle(.icon)
            .disabled(store.machineLoading)
            .hoverHint("Measure again")
        }
        .frame(minHeight: 30)
        .padding(.top, 2)
        .padding(.bottom, 18)
    }

    private static func measuredLine(_ collectedAt: String) -> String {
        let whole = collectedAt.replacingOccurrences(of: #"\.\d+"#, with: "", options: .regularExpression)
        guard let date = ISO8601DateFormatter().date(from: whole) else { return "Measured \(collectedAt)" }
        let day = date.formatted(.dateTime.day().month(.abbreviated).year())
        let time = date.formatted(.dateTime.hour(.twoDigits(amPM: .omitted)).minute().timeZone(.localizedGMT(.short)))
        return "Measured \(day) at \(time)"
    }

    private func cpuGauge(_ host: MachineHost) -> some View {
        let load = host.loadPerCore
        return Gauge(
            title: "Load per core",
            symbol: "cpu",
            value: load.map { String(format: "%.2f×", $0) } ?? "–",
            detail: host.loadAverage.map { String(format: "1m %.1f · 5m %.1f on %d cores", $0[0], $0[1], host.cores) }
                ?? "\(host.cores) cores",
            fraction: load
        )
    }

    private func memoryGauge(_ memory: MachineMemory?) -> some View {
        Gauge(
            title: "Memory",
            symbol: "memorychip",
            value: memory.map { Bytes.format($0.usedBytes) } ?? "–",
            detail: memory.map { "of \(Bytes.format($0.totalBytes)) in use" } ?? "unavailable",
            fraction: memory?.fraction
        )
    }

    private func diskGauge(_ disk: MachineDisk?) -> some View {
        Gauge(
            title: "Disk",
            symbol: "internaldrive",
            value: disk.map { "\(Bytes.format($0.availableBytes)) free" } ?? "–",
            detail: disk.map { "of \(Bytes.format($0.totalBytes))" } ?? "unavailable",
            fraction: disk?.usedFraction
        )
    }

    private func cleanup(_ status: MachineStatus) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            BlockHeading(title: "Cleanup", caption: "\(Bytes.format(status.reclaimableBytes)) in regenerable caches")
            if let result = store.lastCleanup {
                Text(cleanupSummary(result))
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textSubtle)
                    .padding(.top, -2)
            }
            RowBlock {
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

extension EnvironmentValues {
    /// Opens the page on this tab; the pages smoke uses it.
    @Entry var machinePreviewSection: MachineView.Section?
}

enum Bytes {
    static func format(_ bytes: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
    }
}

/// One host measure: a label with an icon, the value, a thin meter and a mono detail line.
private struct Gauge: View {
    let title: String
    let symbol: String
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
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 6) {
                Image(systemName: symbol).font(.system(size: 11))
                Text(title)
            }
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(Theme.textSubtle)
            Text(value)
                .font(.system(size: 28, weight: .semibold))
                .tracking(-0.7)
                .monospacedDigit()
                .lineLimit(1)
                .minimumScaleFactor(0.6)
                .padding(.top, 4)
                .padding(.bottom, 2)
            Meter(value: fraction ?? 0, tone: tone)
                .opacity(fraction == nil ? 0 : 1)
                .padding(.top, 9)
                .padding(.bottom, 8)
            Text(detail)
                .font(.system(size: 11.5, design: .monospaced))
                .foregroundStyle(Theme.textSubtle)
                .lineLimit(1)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }
}

/// Heaviest processes, each with a thin bar sized against the list's largest.
private struct ProcessList: View {
    let title: String
    let processes: [MachineProcess]
    let format: (MachineProcess) -> String
    let weight: (MachineProcess) -> Double

    var body: some View {
        let largest = processes.map(weight).max() ?? 1
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.system(size: Theme.secondary, weight: .semibold))
            ForEach(processes) { process in
                HStack(spacing: 12) {
                    Text(process.name)
                        .font(.system(size: Theme.secondary))
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .help("pid \(process.pid)")
                    ZStack(alignment: .leading) {
                        Capsule().fill(Theme.selection)
                        Capsule()
                            .fill(Theme.textSubtle.opacity(0.7))
                            .frame(width: 84 * (largest > 0 ? weight(process) / largest : 0))
                    }
                    .frame(width: 84, height: 3)
                    Text(format(process))
                        .font(.system(size: 12.5, design: .monospaced))
                        .foregroundStyle(Theme.textMuted)
                        .frame(width: 62, alignment: .trailing)
                }
                .frame(height: 30)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct CleanupRow: View {
    let target: CleanupTarget
    let cleaning: Bool
    let busy: Bool
    let clean: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 14) {
            VStack(alignment: .leading, spacing: 1) {
                HStack(spacing: 8) {
                    Text(target.label).font(.system(size: 13.5, weight: .medium))
                    Text(Bytes.format(target.sizeBytes))
                        .font(.system(size: 12.5, design: .monospaced))
                        .foregroundStyle(target.sizeBytes > 1 << 30 ? Theme.attention : Theme.textSubtle)
                    switch target.state {
                    case "missing": StateTag(text: "Not present")
                    case "unreadable": StateTag(text: "No access", tone: .danger)
                    case "partial": StateTag(text: "At least", tone: .attention)
                    default: EmptyView()
                    }
                }
                Text(target.description)
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textMuted)
                if let reason = target.reason, target.state != "ok" {
                    note(reason)
                }
                if !target.largest.isEmpty {
                    note(target.largest.map { "\($0.name) \(Bytes.format($0.sizeBytes))" }.joined(separator: " · "), mono: true)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
                note(target.path, mono: true).textSelection(.enabled)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if cleaning {
                ProgressView().controlSize(.small)
            } else {
                Button("Clean", action: clean)
                    .disabled(busy || !target.cleanable)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .frame(minHeight: 56, alignment: .top)
    }

    private func note(_ text: String, mono: Bool = false) -> some View {
        Text(text)
            .font(mono ? .system(size: 12, design: .monospaced) : .system(size: 12))
            .foregroundStyle(Theme.textSubtle)
            .lineLimit(2)
    }
}
