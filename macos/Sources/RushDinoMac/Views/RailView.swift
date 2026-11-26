import RushDinoCore
import SwiftUI

/// The outer rail on the window frame: Home, Brain, then Machine; Settings at the bottom with the
/// server connection state. It stays when the side list is hidden.
struct RailView: View {
    @Bindable var store: AppStore

    static let width: CGFloat = 52

    private var homeUpdates: Int {
        store.conversationActivityCount[AppStore.defaultDesktopConversationID] ?? 0
    }

    var body: some View {
        VStack(spacing: 4) {
            RailItem(symbol: "house", title: "Home", selected: store.railSection == .home, dot: homeUpdates > 0 ? Theme.accent : nil) {
                store.openMainChat()
            }
            .accessibilityValue(homeUpdates > 0 ? "\(homeUpdates) new updates" : "")
            RailItem(symbol: "book", title: "Brain", selected: store.railSection == .brain) {
                store.openBrain(.memory)
            }
            Rectangle()
                .fill(Theme.hair2)
                .frame(width: 20, height: 1)
                .padding(.vertical, 4)
                .accessibilityHidden(true)
            RailItem(symbol: Destination.machine.symbol, title: Destination.machine.title, selected: store.railSection == .machine) {
                store.loadDestination(.machine)
            }
            Spacer(minLength: 8)
            settings
        }
        .padding(.top, RootView.titleBarHeight + 4)
        .padding(.bottom, 12)
        .frame(maxHeight: .infinity)
    }

    private var settings: some View {
        let live = store.booted && store.error == nil
        return RailItem(
            symbol: "slider.horizontal.3", title: "Settings", selected: store.railSection == .settings,
            dot: live ? nil : Theme.textSubtle
        ) {
            store.openSettings()
        }
        .help("Settings · \(live ? "Connected" : "Starting") (⌘,)")
        .accessibilityValue(live ? "Connected" : "Starting")
    }
}

/// One rail icon: a quiet glyph, a hover tint, and a `canvas` face inside a hairline ring when current.
private struct RailItem: View {
    let symbol: String
    let title: String
    let selected: Bool
    var dot: Color?
    let action: () -> Void

    @State private var hovering = false
    @FocusState private var focused: Bool
    @Environment(\.controlPreview) private var preview

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md)
        let hovered = hovering || preview == .hover
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 15))
                .foregroundStyle(selected || hovered ? Theme.text : Theme.icon)
                .frame(width: 32, height: 32)
                .background(selected ? Theme.canvas : hovered ? Theme.hover : .clear, in: shape)
                .overlay { if selected { shape.strokeBorder(Theme.hair2) } }
                .overlay(alignment: .topTrailing) {
                    if let dot {
                        Circle().fill(dot).frame(width: 6, height: 6).padding(5)
                    }
                }
                .contentShape(shape)
        }
        .buttonStyle(.plain)
        .focused($focused)
        .focusRing(focused, radius: Theme.Radius.md)
        .onHover { hovering = $0 }
        .help(title)
        .accessibilityLabel(title)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}
