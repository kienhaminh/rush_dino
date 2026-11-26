import AppKit
import XCTest
@testable import RushDinoMac

final class TypographyTests: XCTestCase {
    /// The bundled faces decode and register, so `.ui` and `.mono` never fall back to SF.
    func testEveryBundledFaceRegisters() {
        AppFonts.register()
        XCTAssertTrue(AppFonts.registered)
        for face in AppFonts.Face.allCases {
            XCTAssertNotNil(NSFont(name: face.rawValue, size: 13), "\(face.rawValue) did not register")
        }
    }
}
