import RushDinoCore
import SwiftUI

/// Floating search panel for messages in the current chat.
struct SearchView: View {
    @Bindable var store: AppStore
    @State private var query = ""
    @State private var selectedIndex = 0
    @FocusState private var searchFocused: Bool

    private var needle: String {
        query.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var matches: [ChatMessage] {
        guard !needle.isEmpty else { return [] }
        return store.messages.filter {
            $0.role != .system && $0.content.localizedStandardContains(needle)
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 18))
                    .foregroundStyle(Theme.textMuted)
                TextField("Search current chat…", text: $query)
                    .textFieldStyle(.plain)
                    .font(.system(size: 18))
                    .focused($searchFocused)
                    .onSubmit(openSelectedResult)
                    .onKeyPress(.downArrow) {
                        selectedIndex = min(selectedIndex + 1, max(matches.count - 1, 0))
                        return .handled
                    }
                    .onKeyPress(.upArrow) {
                        selectedIndex = max(selectedIndex - 1, 0)
                        return .handled
                    }
                Button { store.searchVisible = false } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(Theme.textMuted)
                        .frame(width: 24, height: 24)
                }
                .buttonStyle(.plain)
                .hoverHint("Close")
            }
            .padding(.horizontal, 20)
            .frame(height: 64)

            Rectangle().fill(Theme.border).frame(height: 1)

            if needle.isEmpty || matches.isEmpty {
                Text(needle.isEmpty ? "Search messages in this chat" : "No matching messages")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .frame(maxWidth: .infinity, minHeight: 120)
            } else {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(spacing: 4) {
                            ForEach(matches.indices, id: \.self) { index in
                                resultRow(matches[index], selected: index == selectedIndex)
                                    .id(index)
                                    .onHover { if $0 { selectedIndex = index } }
                            }
                        }
                        .padding(8)
                    }
                    .frame(maxHeight: 360)
                    .onChange(of: selectedIndex) { proxy.scrollTo(selectedIndex) }
                }
            }

            Rectangle().fill(Theme.border).frame(height: 1)
            HStack(spacing: 14) {
                Text("↑↓ Navigate")
                Text("↵ Open chat")
                Spacer()
                Text("Esc Close")
            }
            .font(.system(size: Theme.micro))
            .foregroundStyle(Theme.textMuted)
            .padding(.horizontal, 20)
            .frame(height: 38)
        }
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
        .overlay(RoundedRectangle(cornerRadius: Theme.Radius.lg).strokeBorder(Theme.border))
        .shadow(color: .black.opacity(0.08), radius: 16, y: 4)
        .onAppear { searchFocused = true }
        .onChange(of: query) { selectedIndex = 0 }
        .onExitCommand { store.searchVisible = false }
    }

    private func resultRow(_ message: ChatMessage, selected: Bool) -> some View {
        Button {
            store.searchVisible = false
            store.loadDestination(.chat)
        } label: {
            VStack(alignment: .leading, spacing: 5) {
                Text(message.role == .user ? "You" : message.role == .tool ? "Tool" : "RushDino")
                    .font(.system(size: Theme.micro, weight: .semibold))
                    .foregroundStyle(Theme.accentText)
                Text(message.content)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.text)
                    .lineLimit(2)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(selected ? Theme.fill : .clear, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func openSelectedResult() {
        guard !matches.isEmpty else { return }
        store.searchVisible = false
        store.loadDestination(.chat)
    }
}
