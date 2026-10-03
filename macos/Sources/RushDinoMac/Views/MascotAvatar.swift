import Lottie
import SwiftUI

/// Pocket Rex, the app's mascot, looping its Lottie in onboarding and empty states; frame 0 when
/// Reduce Motion is on.
struct MascotAvatar: View {
    var size: CGFloat = 64

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private static let animation = try? LottieAnimation.from(data: Data(MascotLottie.json.utf8))

    var body: some View {
        if let animation = Self.animation {
            LottieView(animation: animation)
                .configuration(LottieConfiguration(renderingEngine: .mainThread))
                .playbackMode(reduceMotion
                    ? .paused(at: .progress(0))
                    : .playing(.fromProgress(0, toProgress: 1, loopMode: .loop)))
                .resizable()
                .frame(width: size, height: size)
                .accessibilityHidden(true)
        } else {
            DinoAvatar(size: size)
        }
    }
}
