import SwiftUI

/// Search screen: filter the chat history and jump back to the chat.
struct SearchView: View {
    @Bindable var store: AppStore
    @State private var query = ""

    private var needle: String {
        query.trimmingCharacters(in: .whitespaces).lowercased()
    }

    var body: some View {
        let matches = needle.isEmpty ? [] : store.messages.filter {
            $0.role != .system && $0.content.lowercased().contains(needle)
        }
        VStack(alignment: .leading, spacing: 12) {
            PageTitle(text: "Search")
            TextField("Search messages", text: $query)
                .textFieldStyle(.roundedBorder)
                .frame(maxWidth: 480)
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 4) {
                    if matches.isEmpty {
                        Text(needle.isEmpty ? "Type to search the chat." : "Nothing matches “\(needle)”.")
                            .font(.system(size: Theme.secondary))
                            .foregroundStyle(Theme.ash)
                    }
                    ForEach(matches) { message in
                        Button { store.loadDestination(.chat) } label: {
                            Text(message.content)
                                .lineLimit(2)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .buttonStyle(.borderless)
                        .padding(.vertical, 4)
                    }
                }
                .padding(.top, 8)
            }
        }
        .padding(.horizontal, 32)
        .padding(.vertical, 16)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}
