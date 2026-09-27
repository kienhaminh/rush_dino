import SwiftUI

/// Every control in every state, rendered by the pages smoke as the control kit's reference sheet.
struct ControlsGallery: View {
    private let states: [(String, ControlPreview?, Bool)] = [
        ("Rest", nil, true), ("Hover", .hover, true), ("Pressed", .pressed, true),
        ("Focused", .focused, true), ("Disabled", nil, false),
    ]

    var body: some View {
        VStack(alignment: .leading, spacing: 28) {
            Text("Controls").font(.system(size: Theme.title, weight: .semibold))
            section("Buttons") {
                stateRow("Primary") { Button("Save changes") {}.buttonStyle(.primary) }
                stateRow("Secondary") { Button("Cancel") {} }
                stateRow("Destructive") { Button("Delete…", role: .destructive) {} }
                stateRow("Ghost") { Button("Refresh", systemImage: "arrow.clockwise") {}.buttonStyle(.ghost) }
                stateRow("Icon") { Button("Settings", systemImage: "gearshape") {}.labelStyle(.iconOnly).buttonStyle(.icon) }
                stateRow("Link") { Button("Show all") {}.buttonStyle(.textLink) }
                sizeRow("Sizes") { size in
                    HStack(spacing: 8) {
                        Button("Approve once") {}.buttonStyle(.primary)
                        Button("Deny") {}
                    }
                    .controlSize(size)
                }
                row("Menu and square keys") {
                    HStack(spacing: 12) {
                        MenuPicker("Source", selection: .constant("all"), options: ["all", "cron"]) {
                            $0 == "all" ? "All sources" : $0.capitalized
                        }
                        .fixedSize()
                        Button {} label: { Image(systemName: "plus") }.buttonStyle(.secondarySquare)
                        Button {} label: { Image(systemName: "arrow.up").fontWeight(.bold) }.buttonStyle(.primarySquare)
                    }
                }
                row("On a card") {
                    HStack(spacing: 8) {
                        Button("Add member", systemImage: "plus") {}.buttonStyle(.primary)
                        Button("Browse…") {}
                        Button("Refresh", systemImage: "arrow.clockwise") {}.labelStyle(.iconOnly).buttonStyle(.icon)
                    }
                    .padding(16)
                    .card(fill: Theme.surface)
                }
            }
            section("Switches") {
                stateRow("Off") { Toggle("Accept", isOn: .constant(false)) }
                stateRow("On") { Toggle("Accept", isOn: .constant(true)) }
                sizeRow("Sizes") { size in
                    HStack(spacing: 12) {
                        Toggle("Off", isOn: .constant(false)).labelsHidden()
                        Toggle("On", isOn: .constant(true)).labelsHidden()
                    }
                    .controlSize(size)
                }
                row("Master Switch") {
                    HStack(spacing: 24) {
                        masterSwitch(on: true)
                        masterSwitch(on: false)
                        masterSwitch(on: true).disabled(true)
                    }
                }
            }
            section("Tick boxes") {
                stateRow("Off") { Toggle("web_search", isOn: .constant(false)).toggleStyle(.tickBox) }
                stateRow("On") { Toggle("web_search", isOn: .constant(true)).toggleStyle(.tickBox) }
            }
            section("Segmented") {
                row("Text") { Segmented(options: ["Overview", "Breakdown", "Compare", "Epochs"], selected: "Compare") }
                row("Symbols") {
                    SegmentedControl("View mode", selection: .constant(HerdViewMode.grid), title: \.title, symbol: \.symbol)
                        .controlSize(.small)
                        .fixedSize()
                }
            }
            section("Fields") {
                row("Empty") { field("", placeholder: "Find a member") }
                row("Filled") { field("data, analytics", placeholder: "") }
                row("Focused") { field("sk-ant-", placeholder: "").environment(\.controlPreview, .focused) }
                row("Disabled") { field("Locked", placeholder: "").disabled(true) }
                row("Secure") {
                    SecureField("Paste the new value", text: .constant("sk-ant-secret"))
                        .textFieldStyle(.well)
                        .frame(width: 320)
                }
            }
            section("In context") {
                row("Approval gate") {
                    HStack(alignment: .top, spacing: 24) {
                        ApprovalCard(
                            tool: "exec.process",
                            arguments: .object(["command": .string("cargo test --workspace"), "cwd": .string("~/Code/RushDino")]),
                            source: "desktop",
                            decide: { _ in }
                        )
                        .frame(width: 360)
                        VStack(alignment: .leading, spacing: 12) {
                            DinoAvatar(size: 56)
                            Button("Add member", systemImage: "plus") {}.buttonStyle(.primary)
                            Text("A link to the trace").foregroundStyle(Theme.accentText)
                        }
                    }
                }
            }
            section("Meters") {
                row("Tones") {
                    VStack(spacing: 10) {
                        Meter(value: 0.35)
                        Meter(value: 0.8, tone: .attention)
                        Meter(value: 1, tone: .danger)
                        Meter(value: 0.6, tone: .success)
                    }
                    .frame(width: 320)
                }
            }
        }
        .padding(32)
        .frame(width: 1180, alignment: .leading)
        .background(Theme.canvas)
        .foregroundStyle(Theme.text)
        .controlKit()
    }

    private func section<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(title).font(.system(size: Theme.headline, weight: .semibold))
            content()
        }
    }

    private func row<Content: View>(_ label: String, @ViewBuilder content: () -> Content) -> some View {
        HStack(alignment: .center, spacing: 0) {
            Text(label)
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
                .frame(width: 140, alignment: .leading)
            content()
        }
    }

    private func stateRow<Content: View>(_ label: String, @ViewBuilder content: @escaping () -> Content) -> some View {
        row(label) {
            HStack(spacing: 0) {
                ForEach(states, id: \.0) { state in
                    VStack(alignment: .leading, spacing: 6) {
                        content()
                            .environment(\.controlPreview, state.1)
                            .disabled(!state.2)
                        Text(state.0).font(.system(size: Theme.micro)).foregroundStyle(Theme.textMuted)
                    }
                    .frame(width: 190, alignment: .leading)
                }
            }
        }
    }

    private func sizeRow<Content: View>(_ label: String, @ViewBuilder content: @escaping (ControlSize) -> Content) -> some View {
        row(label) {
            HStack(alignment: .bottom, spacing: 32) {
                ForEach([ControlSize.mini, .small, .regular, .large], id: \.self) { size in
                    content(size)
                }
            }
        }
    }

    private func masterSwitch(on: Bool) -> some View {
        Toggle("Master Switch", isOn: .constant(on))
            .toggleStyle(.masterSwitch)
            .controlSize(.large)
            .font(.system(size: Theme.secondary, weight: .medium))
            .foregroundStyle(Theme.textMuted)
    }

    private func field(_ text: String, placeholder: String) -> some View {
        TextField(placeholder, text: .constant(text))
            .textFieldStyle(.well)
            .frame(width: 320)
    }
}

private struct Segmented: View {
    let options: [String]
    @State var selected: String

    var body: some View {
        SegmentedControl(label: "Section", selection: $selected, options: options, title: { $0 })
            .fixedSize()
    }
}
