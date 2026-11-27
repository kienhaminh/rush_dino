import RushDinoCore
import SwiftUI

extension RootView {
    /// Height of a tab in a page header.
    static let headerControlHeight: CGFloat = 26
}

/// A page of the workspace: the header (breadcrumb on the left, status controls on the right), the
/// global banners, then the content.
struct PageScaffold<Leading: View, Content: View>: View {
    @Bindable var store: AppStore
    let title: String
    var subtitle: String?
    /// The subtitle names the thing on the page (a teammate) rather than describing it.
    var subtitleIsName = false
    var showsStatus = true
    var showsBreadcrumb = true
    /// A hairline under the header; chat floats its transcript under a bare header instead.
    var showsDivider = true
    /// Chat names its bot in a chip at the header's centre instead of a leading title.
    var centersTitle = false
    @ViewBuilder var leading: Leading
    @ViewBuilder var content: Content

    var body: some View {
        VStack(spacing: 0) {
            header
                .overlay(alignment: .bottom) {
                    if showsDivider { Rectangle().fill(Theme.hair).frame(height: 1) }
                }
                .zIndex(1)
            if let error = store.error {
                ErrorBanner(message: error) { store.dismissError() }
                    .padding(.top, 4)
            }
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .clipped()
        }
    }

    private var header: some View {
        HStack(spacing: 8) {
            if store.sideList != nil && !store.sidebarVisible {
                TitleBarHosted(content: HStack(spacing: 2) {
                    SidebarToggle(store: store)
                    if store.sideList == .home { SearchToggle(store: store) }
                })
                .fixedSize()
            }
            if showsBreadcrumb && !centersTitle {
                Breadcrumb(title: title, subtitle: subtitle, subtitleIsName: subtitleIsName)
            }
            leading
            Spacer(minLength: 12)
            if showsStatus {
                TitleBarHosted(content: HeaderStatus(store: store))
                    .fixedSize()
            }
        }
        .padding(.leading, 20)
        .padding(.trailing, 12)
        .frame(height: RootView.headerHeight)
        .overlay {
            if centersTitle {
                HStack(spacing: 8) {
                    MascotAvatar(size: 18, animated: false).frame(width: 18, height: 18)
                    Text(title).font(.ui(Theme.body, .medium))
                }
                .padding(.horizontal, 10)
                .frame(height: 30)
                .background(Theme.item, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(.isHeader)
            }
        }
    }
}

extension PageScaffold where Leading == EmptyView {
    init(
        store: AppStore, title: String, subtitle: String? = nil, subtitleIsName: Bool = false,
        showsStatus: Bool = true, showsBreadcrumb: Bool = true, showsDivider: Bool = true, centersTitle: Bool = false,
        @ViewBuilder content: () -> Content
    ) {
        self.init(
            store: store, title: title, subtitle: subtitle, subtitleIsName: subtitleIsName,
            showsStatus: showsStatus, showsBreadcrumb: showsBreadcrumb, showsDivider: showsDivider, centersTitle: centersTitle,
            leading: { EmptyView() }, content: content
        )
    }
}

struct Breadcrumb: View {
    let title: String
    var subtitle: String?
    var subtitleIsName = false

    var body: some View {
        HStack(spacing: 8) {
            Text(title)
                .font(.ui(Theme.headline, .medium))
                .lineLimit(1)
            if let subtitle {
                Text("/").foregroundStyle(Theme.textSubtle)
                Text(subtitle)
                    .font(.ui(Theme.headline, subtitleIsName ? .medium : .regular))
                    .foregroundStyle(subtitleIsName ? Theme.text : Theme.textSubtle)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

/// Right side of a page header: background work and the chat's Dino settings toggle.
struct HeaderStatus: View {
    @Bindable var store: AppStore

    var body: some View {
        HStack(spacing: 4) {
            BackgroundWorkToggle(store: store)
            if store.showsChat { DinoPanelToggle(store: store) }
        }
    }
}
