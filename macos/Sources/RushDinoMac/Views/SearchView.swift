import SwiftUI

/// Search screen: filter conversations by title and jump to one.
struct SearchView: View {
    @Bindable var store: AppStore
    @State private var query = ""

    private var needle: String {
        query.trimmingCharacters(in: .whitespaces).lowercased()
    }

    var body: some View {
        let matches = store.conversations.filter {
            needle.isEmpty || $0.title.lowercased().contains(needle)
        }
        VStack(alignment: .leading, spacing: 12) {
            PageTitle(text: "Search")
            TextField("Search conversations", text: $query)
                .textFieldStyle(.roundedBorder)
                .frame(maxWidth: 480)
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 4) {
                    if matches.isEmpty {
                        Text(needle.isEmpty ? "No conversations yet." : "Nothing matches “\(needle)”.")
                            .font(.system(size: Theme.secondary))
                            .foregroundStyle(Theme.ash)
                    }
                    ForEach(matches) { conversation in
                        Button(conversation.title) { store.selectConversation(conversation.id) }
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
