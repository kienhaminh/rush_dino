import XCTest
@testable import RushDinoCore

/// Failure modes: trashing the home folder, `~/Library`, a top-level or system
/// folder, or anything outside home and `/Applications`; the data-volume
/// prefix hiding a system path; a `..` or shared-prefix path slipping through.
final class DiskTrashPolicyTests: XCTestCase {
    private let home = "/Users/kien"
    private func refused(_ path: String) -> Bool {
        DiskTrashPolicy.refusal(path: path, home: home) != nil
    }

    func testRefusesFoldersTheSystemOrUserNeeds() {
        for path in [
            "/", "/Users", "/Applications", "/Library", "/System", "/System/Volumes/Data",
            "/System/Volumes/Data/Users", "/private/var/folders/x", "/usr/local/lib",
            "/Users/kien", "/Users/kien/", "/Users/kien/Library", "/System/Volumes/Data/Users/kien/Library",
            "/Users/kien/../other/file", "/Users/kiento/Downloads/a.zip", "/Users/other/Downloads/a.zip",
            "/Applications/Utilities", "/Applications/Safari.app/Contents", "/Library/Caches/x",
        ] {
            XCTAssertTrue(refused(path), path)
        }
    }

    func testAllowsItemsInsideHomeAndApps() {
        for path in [
            "/Users/kien/Downloads", "/Users/kien/Downloads/big.dmg", "/Users/kien/Library/Caches/com.app",
            "/System/Volumes/Data/Users/kien/Movies/clip.mov", "/Applications/Foo.app",
            "/System/Volumes/Data/Applications/Bar.app",
        ] {
            XCTAssertFalse(refused(path), path)
        }
    }
}
