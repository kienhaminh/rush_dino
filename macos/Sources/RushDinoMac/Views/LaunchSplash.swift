import SwiftUI

/// Covers the window while `AppStore.boot()` runs: the dino inks in as launch
/// steps finish. A failed launch shows the error with Retry.
struct LaunchSplash: View {
    let store: AppStore

    var body: some View {
        VStack(spacing: 20) {
            if let failure = store.bootFailure {
                DinoProgress(value: 0, size: 112)
                VStack(spacing: 8) {
                    Text("RushDino could not start")
                        .font(.system(size: Theme.headline, weight: .semibold))
                    Text(failure)
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                        .multilineTextAlignment(.center)
                        .textSelection(.enabled)
                        .frame(maxWidth: 420)
                }
                Button("Retry") { store.retryBoot() }
                    .buttonStyle(.primary)
            } else {
                TimelineView(.animation(minimumInterval: 1.0 / 30)) { context in
                    let elapsed = context.date.timeIntervalSince(store.bootStepStartedAt)
                    DinoProgress(value: store.bootStep.progress(after: elapsed), size: 112)
                }
                Text(store.bootStep.label)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Theme.canvas)
        .foregroundStyle(Theme.text)
    }
}
