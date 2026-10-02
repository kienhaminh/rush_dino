import SwiftUI

private struct WorkspaceContentWidthKey: EnvironmentKey {
    static let defaultValue: CGFloat = 900
}

extension EnvironmentValues {
    var workspaceContentWidth: CGFloat {
        get { self[WorkspaceContentWidthKey.self] }
        set { self[WorkspaceContentWidthKey.self] = newValue }
    }
}
