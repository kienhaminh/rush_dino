import SwiftUI

extension Label where Title == Text, Icon == AppIcon {
    init(_ title: String, icon: AppIcon.Name) {
        self.init { Text(title) } icon: { AppIcon(icon, size: 14) }
    }
}

extension Button where Label == SwiftUI.Label<Text, AppIcon> {
    init(_ title: String, icon: AppIcon.Name, role: ButtonRole? = nil, action: @escaping () -> Void) {
        self.init(role: role, action: action) { SwiftUI.Label(title, icon: icon) }
    }
}

struct AppUnavailableView: View {
    let title: String
    let icon: AppIcon.Name
    let description: Text?

    init(_ title: String, icon: AppIcon.Name, description: Text? = nil) {
        self.title = title
        self.icon = icon
        self.description = description
    }

    var body: some View {
        ContentUnavailableView {
            Label { Text(title) } icon: { AppIcon(icon, size: 40) }
        } description: {
            if let description { description }
        }
    }
}
