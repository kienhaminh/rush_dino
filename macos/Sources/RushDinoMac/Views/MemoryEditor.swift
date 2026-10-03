import AppKit
import SwiftUI

/// Monospaced markdown editor for a memory file: the `#` and `-` markers fade and headings are bolder,
/// so the structure reads without leaving plain text.
struct MemoryEditor: NSViewRepresentable {
    @Binding var text: String
    var isEditable = true
    var label: String
    @Environment(\.colorScheme) private var colorScheme

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSTextView.scrollableTextView()
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        guard let textView = scroll.documentView as? NSTextView else { return scroll }
        textView.delegate = context.coordinator
        textView.drawsBackground = false
        textView.isRichText = false
        textView.allowsUndo = true
        textView.isAutomaticQuoteSubstitutionEnabled = false
        textView.isAutomaticDashSubstitutionEnabled = false
        textView.isAutomaticSpellingCorrectionEnabled = false
        textView.isContinuousSpellCheckingEnabled = false
        textView.textContainerInset = NSSize(width: 24, height: 20)
        textView.insertionPointColor = NSColor(Theme.accent)
        textView.string = text
        MemoryStyle.apply(to: textView)
        textView.setAccessibilityLabel(label)
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        context.coordinator.parent = self
        guard let textView = scroll.documentView as? NSTextView else { return }
        textView.isEditable = isEditable
        textView.setAccessibilityLabel(label)
        textView.insertionPointColor = NSColor(Theme.accent)
        if textView.string != text {
            let selection = textView.selectedRanges
            textView.string = text
            textView.selectedRanges = selection.filter { $0.rangeValue.upperBound <= (text as NSString).length }
            MemoryStyle.apply(to: textView)
        } else if context.coordinator.scheme != colorScheme {
            MemoryStyle.apply(to: textView)
        }
        context.coordinator.scheme = colorScheme
    }

    final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: MemoryEditor
        var scheme: ColorScheme?

        init(_ parent: MemoryEditor) { self.parent = parent }

        func textDidChange(_ notification: Notification) {
            guard let textView = notification.object as? NSTextView else { return }
            parent.text = textView.string
            MemoryStyle.apply(to: textView)
        }
    }
}

enum MemoryStyle {
    private static let lineHeight: CGFloat = 22.75

    static func apply(to textView: NSTextView) {
        guard !textView.hasMarkedText(), let storage = textView.textStorage else { return }
        let regular = NSFont.monospacedSystemFont(ofSize: 13, weight: .regular)
        let text = NSColor(Theme.text)
        let muted = NSColor(Theme.textSubtle)
        let paragraph = NSMutableParagraphStyle()
        paragraph.minimumLineHeight = lineHeight
        paragraph.maximumLineHeight = lineHeight
        let base: [NSAttributedString.Key: Any] = [.font: regular, .foregroundColor: text, .paragraphStyle: paragraph]
        textView.typingAttributes = base

        let string = storage.string as NSString
        storage.beginEditing()
        storage.setAttributes(base, range: NSRange(location: 0, length: string.length))
        string.enumerateSubstrings(in: NSRange(location: 0, length: string.length), options: .byLines) { line, range, _, _ in
            guard let line else { return }
            if let heading = line.range(of: #"^#{1,3} "#, options: .regularExpression) {
                let markers = NSRange(heading, in: line)
                let level = markers.length - 1
                let font = NSFont.monospacedSystemFont(ofSize: level == 1 ? 15 : 13, weight: .semibold)
                storage.addAttribute(.font, value: font, range: range)
                storage.addAttributes(
                    [.foregroundColor: muted, .font: NSFont.monospacedSystemFont(ofSize: level == 1 ? 15 : 13, weight: .regular)],
                    range: NSRange(location: range.location, length: markers.length)
                )
            } else if line.hasPrefix("- ") {
                let hanging = NSMutableParagraphStyle()
                hanging.minimumLineHeight = lineHeight
                hanging.maximumLineHeight = lineHeight
                hanging.headIndent = 16
                storage.addAttribute(.paragraphStyle, value: hanging, range: range)
                storage.addAttribute(.foregroundColor, value: muted, range: NSRange(location: range.location, length: 2))
            }
        }
        storage.endEditing()
    }
}
