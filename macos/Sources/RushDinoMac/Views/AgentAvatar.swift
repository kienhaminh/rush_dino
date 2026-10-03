import Lottie
import SwiftUI

extension EnvironmentValues {
    /// Lottie avatar file of each agent that has one, by agent id.
    @Entry var agentAvatars: [String: Data] = [:]
    /// Agents with work running now.
    @Entry var workingAgents: Set<String> = []
}

/// An agent's avatar: its Lottie drawing at rest, playing while the agent has work running; the
/// generic dino head when it has none. Small sizes never play.
struct AgentAvatar: View {
    let id: String
    var size: CGFloat = 44
    var mascot = false

    @Environment(\.agentAvatars) private var avatars
    @Environment(\.workingAgents) private var working
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private static let minimumSizeToPlay: CGFloat = 36

    var body: some View {
        if let data = avatars[id], let animation = AvatarAnimations.animation(id: id, data: data) {
            LottieView(animation: animation)
                .configuration(LottieConfiguration(renderingEngine: .mainThread))
                .playbackMode(mode)
                .resizable()
                .padding(size * 0.06)
                .frame(width: size, height: size)
                .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
                .accessibilityHidden(true)
        } else {
            DinoAvatar(size: size, mascot: mascot)
        }
    }

    private var mode: LottiePlaybackMode {
        let plays = working.contains(id) && size >= Self.minimumSizeToPlay && !reduceMotion
        return plays
            ? .playing(.fromProgress(0, toProgress: 1, loopMode: .loop))
            : .paused(at: .progress(0))
    }
}

/// Parsed animations by agent, so a card redraw does not decode the file again.
@MainActor
private enum AvatarAnimations {
    private static var cache: [String: (data: Data, animation: LottieAnimation)] = [:]

    static func animation(id: String, data: Data) -> LottieAnimation? {
        if let cached = cache[id], cached.data == data { return cached.animation }
        guard let animation = try? LottieAnimation.from(data: data) else { return nil }
        cache[id] = (data, animation)
        return animation
    }
}
