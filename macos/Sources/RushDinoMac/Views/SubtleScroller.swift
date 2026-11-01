import AppKit
import SwiftUI

final class SubtleScroller: NSScroller {
    override class var isCompatibleWithOverlayScrollers: Bool { true }

    override func drawKnobSlot(in slotRect: NSRect, highlight flag: Bool) {}

    override func drawKnob() {
        var knob = rect(for: .knob)
        guard !knob.isEmpty else { return }
        let vertical = bounds.height > bounds.width
        let thickness: CGFloat = 5
        if vertical {
            knob.origin.x = knob.midX - thickness / 2
            knob.size.width = thickness
        } else {
            knob.origin.y = knob.midY - thickness / 2
            knob.size.height = thickness
        }
        let opacity: CGFloat = NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast ? 0.85 : 0.55
        NSColor(Theme.icon).withAlphaComponent(opacity).setFill()
        NSBezierPath(roundedRect: knob, xRadius: thickness / 2, yRadius: thickness / 2).fill()
    }

    static func apply(to view: NSView) {
        if let scroll = view as? NSScrollView {
            if let scroller = scroll.verticalScroller, !(scroller is SubtleScroller) {
                scroll.verticalScroller = replacement(for: scroller)
            }
            if let scroller = scroll.horizontalScroller, !(scroller is SubtleScroller) {
                scroll.horizontalScroller = replacement(for: scroller)
            }
            if scroll.scrollerStyle != .overlay { scroll.scrollerStyle = .overlay }
            if !scroll.autohidesScrollers { scroll.autohidesScrollers = true }
        }
        for subview in view.subviews { apply(to: subview) }
    }

    private static func replacement(for scroller: NSScroller) -> SubtleScroller {
        let replacement = SubtleScroller(frame: scroller.frame)
        replacement.controlSize = .small
        replacement.scrollerStyle = .overlay
        replacement.doubleValue = scroller.doubleValue
        replacement.knobProportion = scroller.knobProportion
        replacement.knobStyle = scroller.knobStyle
        replacement.isEnabled = scroller.isEnabled
        replacement.isHidden = scroller.isHidden
        replacement.target = scroller.target
        replacement.action = scroller.action
        return replacement
    }
}
