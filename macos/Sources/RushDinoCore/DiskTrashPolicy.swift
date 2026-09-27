import Foundation

/// Which scanned paths the Machine page may move to the Trash: items inside
/// the user's home (not home or `~/Library` itself) and apps in `/Applications`.
public enum DiskTrashPolicy {
    static let dataVolume = "/System/Volumes/Data"

    /// A reason `path` cannot be trashed, or nil when it can.
    public static func refusal(path: String, home: String) -> String? {
        let components = path.split(separator: "/", omittingEmptySubsequences: true).map(String.init)
        if components.contains(where: { $0 == "." || $0 == ".." }) {
            return "The path is not normalized."
        }
        var normalized = "/" + components.joined(separator: "/")
        if normalized.hasPrefix(dataVolume + "/") {
            normalized = String(normalized.dropFirst(dataVolume.count))
        }
        let parts = normalized.split(separator: "/").map(String.init)
        let homeParts = home.split(separator: "/").map(String.init)
        if parts.starts(with: homeParts) {
            let inside = parts.dropFirst(homeParts.count)
            if inside.isEmpty || Array(inside) == ["Library"] {
                return "Your home folder and its Library folder stay."
            }
            return nil
        }
        if parts.count == 2, parts[0] == "Applications", parts[1].hasSuffix(".app") {
            return nil
        }
        return "Only items in your home folder and apps in /Applications can be moved to the Trash here."
    }
}
