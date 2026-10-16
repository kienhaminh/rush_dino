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
    let symbol: String
    let title: String
    var showsTelegramLogo = false
    var subtitle: String?
    /// The subtitle names the thing on the page (a workflow, an experiment) rather than describing it.
    var subtitleIsName = false
    var showsStatus = true
    var showsBreadcrumb = true
    @ViewBuilder var leading: Leading
    @ViewBuilder var content: Content

    var body: some View {
        VStack(spacing: 0) {
            header
                .zIndex(1)
            if store.killSwitchEngaged {
                MasterSwitchBanner(store: store)
                    .padding(.top, 4)
            }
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
            if showsBreadcrumb {
                Breadcrumb(symbol: symbol, title: title, showsTelegramLogo: showsTelegramLogo, subtitle: subtitle, subtitleIsName: subtitleIsName)
            }
            leading
            Spacer(minLength: 12)
            if showsStatus {
                TitleBarHosted(content: HeaderStatus(store: store))
                    .fixedSize()
            }
        }
        .padding(.leading, store.sidebarVisible ? 20 : RootView.collapsedTitleInset)
        .padding(.trailing, 14)
        .frame(height: RootView.headerHeight)
    }
}

extension PageScaffold where Leading == EmptyView {
    init(
        store: AppStore, symbol: String, title: String, showsTelegramLogo: Bool = false, subtitle: String? = nil, subtitleIsName: Bool = false,
        showsStatus: Bool = true, showsBreadcrumb: Bool = true, @ViewBuilder content: () -> Content
    ) {
        self.init(
            store: store, symbol: symbol, title: title, showsTelegramLogo: showsTelegramLogo, subtitle: subtitle, subtitleIsName: subtitleIsName,
            showsStatus: showsStatus, showsBreadcrumb: showsBreadcrumb, leading: { EmptyView() }, content: content
        )
    }
}

struct Breadcrumb: View {
    let symbol: String
    let title: String
    var showsTelegramLogo = false
    var subtitle: String?
    var subtitleIsName = false

    var body: some View {
        HStack(spacing: 8) {
            if showsTelegramLogo {
                TelegramLogo().frame(width: 14, height: 14)
            } else {
                Image(systemName: symbol)
                    .font(.system(size: 13))
                    .foregroundStyle(Theme.icon)
            }
            Text(title)
                .font(.system(size: Theme.secondary, weight: .semibold))
                .lineLimit(1)
            if let subtitle {
                Text("/").foregroundStyle(Theme.textSubtle)
                Text(subtitle)
                    .font(.system(size: Theme.secondary, weight: subtitleIsName ? .semibold : .regular))
                    .foregroundStyle(subtitleIsName ? Theme.text : Theme.textSubtle)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

/// Right side of a page header: today's spend, the master switch, and on the chat pages the Dino settings
/// toggle (the panel shows the spend there).
struct HeaderStatus: View {
    @Bindable var store: AppStore

    var body: some View {
        HStack(spacing: 4) {
            if !store.showsChat, store.limitsToday?.global != nil { SpendIndicator(store: store) }
            MasterSwitchButton(store: store)
            BackgroundWorkToggle(store: store)
            if store.showsChat { DinoPanelToggle(store: store) }
        }
    }
}

/// Pill-shaped status control used in page headers.
struct HeaderChip<Label: View>: View {
    @ViewBuilder var label: Label

    var body: some View {
        label
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(Theme.textMuted)
            .padding(.horizontal, 10)
            .frame(height: RootView.headerControlHeight)
            .overlay(Capsule().strokeBorder(Theme.border))
            .contentShape(Capsule())
    }
}
