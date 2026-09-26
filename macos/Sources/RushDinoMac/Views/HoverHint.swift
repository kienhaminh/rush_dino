import SwiftUI

/// Small label shown above a control shortly after the pointer rests on it.
struct HoverHint: ViewModifier {
    let text: String

    @State private var shown = false
    @State private var pending: Task<Void, Never>?

    func body(content: Content) -> some View {
        content
            .onHover { inside in
                pending?.cancel()
                guard inside else {
                    shown = false
                    return
                }
                pending = Task {
                    try? await Task.sleep(for: .milliseconds(400))
                    if !Task.isCancelled { shown = true }
                }
            }
            .simultaneousGesture(TapGesture().onEnded {
                pending?.cancel()
                shown = false
            })
            .onDisappear { pending?.cancel() }
            .overlay(alignment: .top) {
                if shown {
                    Text(text)
                        .font(.system(size: Theme.micro, weight: .medium))
                        .foregroundStyle(Theme.bone)
                        .padding(.horizontal, 7)
                        .padding(.vertical, 4)
                        .background(Theme.ridge, in: RoundedRectangle(cornerRadius: 5))
                        .overlay(RoundedRectangle(cornerRadius: 5).stroke(Theme.ash.opacity(0.3)))
                        .fixedSize()
                        .alignmentGuide(.top) { $0[.bottom] + 6 }
                        .allowsHitTesting(false)
                        .transition(.opacity)
                }
            }
            .animation(.easeOut(duration: 0.12), value: shown)
            .accessibilityLabel(text)
    }
}

extension View {
    func hoverHint(_ text: String) -> some View {
        modifier(HoverHint(text: text))
    }
}
