import AppKit
import SwiftUI

@MainActor
func renderIconCatalog(_ output: URL) throws {
    for (name, scheme, appearance) in [("light", ColorScheme.light, NSAppearance.Name.aqua),
                                      ("dark", ColorScheme.dark, NSAppearance.Name.darkAqua)] {
        try snapshot(
            IconCatalog().environment(\.colorScheme, scheme),
            appearance: appearance,
            size: NSSize(width: 940, height: 880),
            scale: 2,
            to: output.appendingPathComponent("icons-\(name).png")
        )
    }
}

private struct IconCatalog: View {
    private let columns = Array(repeating: GridItem(.flexible(), spacing: 12), count: 8)

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            Text("RushDino · Interface icons")
                .font(.system(size: 22, weight: .semibold))
            Text("16 × 16 grid · 1.4 stroke · round caps and joins · native SVG rendering")
                .font(.system(size: 13))
                .foregroundStyle(Theme.textMuted)
            LazyVGrid(columns: columns, spacing: 10) {
                ForEach(AppIcon.Name.allCases, id: \.self) { name in
                    VStack(spacing: 8) {
                        HStack(spacing: 14) {
                            AppIcon(name, size: 16)
                            AppIcon(name, size: 24).foregroundStyle(Theme.accentText)
                        }
                        Text(name.rawValue)
                            .font(.system(size: 10, design: .monospaced))
                            .foregroundStyle(Theme.textMuted)
                    }
                    .frame(maxWidth: .infinity)
                    .frame(height: 52)
                    .padding(.vertical, 4)
                    .background(Theme.fill, in: RoundedRectangle(cornerRadius: 8))
                }
            }
            Spacer(minLength: 0)
        }
        .padding(24)
        .foregroundStyle(Theme.text)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Theme.canvas)
    }
}
