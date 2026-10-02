import AppKit
import RushDinoCore
import SwiftUI

enum SpendFormat {
    static func usd(_ value: Double) -> String {
        value.formatted(.currency(code: "USD").precision(.fractionLength(2)).locale(Locale(identifier: "en_US")))
    }

    static func tokens(_ value: Int) -> String {
        value.formatted(.number.notation(.compactName))
    }

    /// "$1.49 / $5.00", or "$1.49 · no daily cap".
    static func usdLine(_ entry: CapEntry) -> String {
        entry.capUsd.map { "\(usd(entry.usedUsd)) / \(usd($0))" } ?? "\(usd(entry.usedUsd)) · no daily cap"
    }

    static func tokenLine(_ entry: CapEntry) -> String {
        entry.capTokens.map { "\(tokens(entry.usedTokens)) / \(tokens($0)) tokens" }
            ?? "\(tokens(entry.usedTokens)) tokens · no daily cap"
    }

    /// Header label: "$1.49 / $5.00 today", or "$1.49 today" without a cap.
    static func headerLine(_ entry: CapEntry) -> String {
        entry.capUsd.map { "\(usd(entry.usedUsd)) / \(usd($0)) today" } ?? "\(usd(entry.usedUsd)) today"
    }
}

struct AutonomyHeaderControls: View {
    @Bindable var store: AppStore

    var body: some View {
        HStack(spacing: 14) {
            SpendIndicator(store: store)
            MasterSwitchButton(store: store)
        }
    }
}

/// Hosts controls drawn in the title-bar band, where a click would otherwise drag the window.
struct TitleBarHosted<Content: View>: NSViewRepresentable {
    let content: Content

    func makeNSView(context: Context) -> HostingView {
        let view = HostingView(rootView: content)
        view.safeAreaRegions = []
        return view
    }

    func updateNSView(_ view: HostingView, context: Context) {
        view.rootView = content
    }

    final class HostingView: NSHostingView<Content> {
        override var mouseDownCanMoveWindow: Bool { false }
    }
}

/// The main breaker for autonomous work: On lets it run, Off cuts all of it.
struct MasterSwitchButton: View {
    @Bindable var store: AppStore

    var body: some View {
        Button {
            Task { await store.setKillSwitch(engaged: !store.killSwitchEngaged) }
        } label: {
            HStack(spacing: 7) {
                Circle().fill(store.killSwitchEngaged ? Theme.danger : Theme.statusDot)
                    .frame(width: 6, height: 6)
                Text(store.killSwitchEngaged ? "Master switch · Off" : "Master switch · On")
                    .font(.system(size: 12, weight: .medium))
            }
            .foregroundStyle(store.killSwitchEngaged ? Theme.danger : Theme.textMuted)
            .padding(.horizontal, 10)
            .frame(height: 26)
            .overlay { Capsule().strokeBorder(Theme.border, lineWidth: 0.5) }
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Master Switch")
        .accessibilityValue(store.killSwitchEngaged ? "Off" : "On")
        .disabled(store.killSwitch == nil || store.killSwitchPending)
        .help(store.killSwitchEngaged
            ? "Turn autonomous work back on. Plans the switch paused resume."
            : "Turn off all autonomous work: Plans, automations, delegations, and background calls. Chat keeps working.")
    }
}

struct MasterSwitchBanner: View {
    @Bindable var store: AppStore

    var body: some View {
        HStack(spacing: 12) {
            Rectangle().fill(Theme.danger).frame(width: 3)
            Eyebrow(text: "master switch off", color: Theme.danger)
            Text("Autonomous work is off. Chat still works.")
                .font(.system(size: Theme.secondary))
                .frame(maxWidth: .infinity, alignment: .leading)
            if let changedBy = store.killSwitch?.changedBy {
                Meta(text: changedBy)
            }
            Button("Turn On") { Task { await store.setKillSwitch(engaged: false) } }
                .controlSize(.small)
                .disabled(store.killSwitchPending)
                .padding(.trailing, 16)
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(.vertical, 8)
        .background(Theme.dangerSurface, ignoresSafeAreaEdges: [])
    }
}

/// Today's global spend; opens the per-scope breakdown.
struct SpendIndicator: View {
    @Bindable var store: AppStore
    @State private var showing = false

    var body: some View {
        Button { showing.toggle() } label: {
            HStack(spacing: 5) {
                AppIcon(.dollar)
                Text(store.limitsToday?.global.map(SpendFormat.headerLine) ?? "—")
                    .monospacedDigit()
            }
            .font(.system(size: Theme.secondary, weight: .medium))
            .foregroundStyle(tint)
        }
        .buttonStyle(.ghost)
        .help(store.limitsToday?.global?.capUsd == nil
            ? "Today's spend. No global daily cap is set in [limits] daily_usd_global."
            : "Today's spend against the daily caps")
        .popover(isPresented: $showing, arrowEdge: .bottom) {
            SpendPanel(limits: store.limitsToday)
                .frame(width: 340)
        }
    }

    private var tint: Color {
        guard let limits = store.limitsToday else { return Theme.textMuted }
        if limits.global?.exceeded == true { return Theme.danger }
        return limits.projects.contains(where: \.exceeded) ? Theme.attention : Theme.textMuted
    }
}

struct SpendPanel: View {
    let limits: LimitsToday?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                SectionTitle(text: "Spend today", size: .panel)
                Spacer()
                if let limits { Meta(text: limits.day) }
            }
            if let limits {
                ForEach(limits.caps) { entry in
                    CapRow(entry: entry)
                }
                if limits.projects.isEmpty {
                    Meta(text: "No Projects. Only Plan work in a Project counts toward a Project cap.")
                }
            } else {
                ProgressView().controlSize(.small)
            }
        }
        .padding(16)
    }
}

struct CapRow: View {
    let entry: CapEntry

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(entry.displayName)
                    .font(.system(size: Theme.secondary, weight: entry.scope == "global" ? .semibold : .regular))
                    .lineLimit(1)
                Spacer()
                if entry.exceeded {
                    StatusBadge(text: "Cap reached", tone: .danger)
                }
            }
            if let fraction = entry.capUsd.map({ $0 > 0 ? min(entry.usedUsd / $0, 1) : 1 }) {
                Meter(value: fraction, tone: entry.usdExceeded ? .danger : .attention)
            }
            Meta(text: SpendFormat.usdLine(entry))
            Meta(text: SpendFormat.tokenLine(entry))
        }
    }
}

struct MenuBarContent: View {
    @Bindable var store: AppStore

    var body: some View {
        if store.booted {
            Button(store.killSwitchEngaged ? "Turn Master Switch On" : "Turn Master Switch Off") {
                Task { await store.setKillSwitch(engaged: !store.killSwitchEngaged) }
            }
            .disabled(store.killSwitch == nil || store.killSwitchPending)
            Divider()
            if let global = store.limitsToday?.global {
                Text("Spend today: \(SpendFormat.usdLine(global))")
            }
            if store.autoPausedCount > 0 {
                Text("\(store.autoPausedCount) auto-paused")
            }
            Divider()
        } else {
            Text("Starting…")
        }
        Button("Open RushDino") { NSApp.activate(ignoringOtherApps: true) }
    }
}
