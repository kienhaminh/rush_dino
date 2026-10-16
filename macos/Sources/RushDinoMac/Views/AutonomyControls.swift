import AppKit
import RushDinoCore
import SwiftUI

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
            HeaderChip {
                HStack(spacing: 7) {
                    Circle()
                        .fill(store.killSwitchEngaged ? Theme.danger : Tone.success.mark)
                        .frame(width: 6, height: 6)
                    Text("Master switch · \(store.killSwitchEngaged ? "Off" : "On")")
                }
            }
        }
        .buttonStyle(.plain)
        .disabled(store.killSwitch == nil || store.killSwitchPending)
        .accessibilityLabel("Master switch")
        .accessibilityValue(store.killSwitchEngaged ? "Off" : "On")
        .help(store.killSwitchEngaged
            ? "Turn autonomous work back on. Workflows the switch paused resume."
            : "Turn off all autonomous work: Workflows, automations, delegations, and background calls. Chat keeps working.")
    }
}

struct MasterSwitchBanner: View {
    @Bindable var store: AppStore

    var body: some View {
        HStack(spacing: 10) {
            Circle().fill(Theme.attentionFill).frame(width: 6, height: 6)
            Text("Autonomous work is off. Chat still works.")
                .font(.system(size: 12.5))
                .frame(maxWidth: .infinity, alignment: .leading)
            if let changedBy = store.killSwitch?.changedBy {
                Text(changedBy)
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textMuted)
            }
            Button("Turn on") { Task { await store.setKillSwitch(engaged: false) } }
                .controlSize(.small)
                .disabled(store.killSwitchPending)
        }
        .padding(.vertical, 8)
        .padding(.leading, 14)
        .padding(.trailing, 10)
        .background(Theme.attentionSurface, in: RoundedRectangle(cornerRadius: 10))
        .padding(.horizontal, 24)
        .padding(.bottom, 10)
        .accessibilityElement(children: .contain)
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
