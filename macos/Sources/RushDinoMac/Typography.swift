import AppKit
import CoreText
import SwiftUI

/// The app's two families (docs/design.md §4): Be Vietnam Pro for UI and prose, JetBrains Mono for
/// machine-authored text. Both ship inside the binary (`EmbeddedFonts`) and register at launch;
/// if registration fails the system fonts stand in at the same sizes.
enum AppFonts {
    /// PostScript names, read from the font files.
    enum Face: String, CaseIterable {
        case regular = "BeVietnamPro-Regular"
        case medium = "BeVietnamPro-Medium"
        case semibold = "BeVietnamPro-SemiBold"
        case monoRegular = "JetBrainsMono-Regular"
        case monoMedium = "JetBrainsMono-Medium"
    }

    /// Whether the embedded faces are usable; false keeps every call on the system fonts.
    private(set) static var registered = false

    /// Registers the embedded faces for this process. Safe to call more than once.
    static func register() {
        guard !registered else { return }
        // CoreText registers process fonts from files, so the decoded faces go to a private temp folder.
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("RushDinoFonts", isDirectory: true)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var ok = true
        for file in EmbeddedFonts.files {
            let url = folder.appendingPathComponent(file.name)
            guard let packed = Data(base64Encoded: file.deflated, options: .ignoreUnknownCharacters),
                  let data = try? (packed as NSData).decompressed(using: .zlib) as Data,
                  (try? data.write(to: url, options: .atomic)) != nil else {
                ok = false
                continue
            }
            // Fails harmlessly when the face is already installed; it still resolves by name.
            CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil)
        }
        registered = ok && Face.allCases.allSatisfy { NSFont(name: $0.rawValue, size: 12) != nil }
    }

    static func ui(_ weight: Font.Weight) -> Face {
        switch weight {
        // design.md: 400 and 500 carry the UI; 600 only for display and heading (asked for as bold).
        case .medium, .semibold: .medium
        case .bold, .heavy, .black: .semibold
        default: .regular
        }
    }

    static func mono(_ weight: Font.Weight) -> Face {
        switch weight {
        case .medium, .semibold, .bold, .heavy, .black: .monoMedium
        default: .monoRegular
        }
    }
}

extension Font {
    /// Be Vietnam Pro at `size` points.
    static func ui(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
        guard AppFonts.registered else { return .system(size: size, weight: weight) }
        return .custom(AppFonts.ui(weight).rawValue, fixedSize: size)
    }

    /// JetBrains Mono at `size` points.
    static func mono(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
        guard AppFonts.registered else { return .system(size: size, weight: weight, design: .monospaced) }
        return .custom(AppFonts.mono(weight).rawValue, fixedSize: size)
    }
}

extension NSFont {
    /// Be Vietnam Pro for AppKit text views.
    static func ui(_ size: CGFloat, _ weight: Font.Weight = .regular) -> NSFont {
        NSFont(name: AppFonts.ui(weight).rawValue, size: size) ?? .systemFont(ofSize: size, weight: weight.appKit)
    }

    /// JetBrains Mono for AppKit text views.
    static func mono(_ size: CGFloat, _ weight: Font.Weight = .regular) -> NSFont {
        NSFont(name: AppFonts.mono(weight).rawValue, size: size) ?? .monospacedSystemFont(ofSize: size, weight: weight.appKit)
    }
}

private extension Font.Weight {
    var appKit: NSFont.Weight {
        switch self {
        case .medium: .medium
        case .semibold: .semibold
        case .bold: .bold
        default: .regular
        }
    }
}
