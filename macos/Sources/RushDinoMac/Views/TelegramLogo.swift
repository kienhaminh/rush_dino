import SwiftUI

struct TelegramLogo: View {
    var body: some View {
        Circle()
            .fill(LinearGradient(
                colors: [Color(red: 42 / 255, green: 171 / 255, blue: 238 / 255),
                         Color(red: 34 / 255, green: 158 / 255, blue: 217 / 255)],
                startPoint: .top, endPoint: .bottom
            ))
            .overlay { TelegramPlane().fill(.white) }
            .aspectRatio(1, contentMode: .fit)
            .accessibilityHidden(true)
    }
}

private struct TelegramPlane: Shape {
    func path(in rect: CGRect) -> Path {
        var path = Path()
        path.move(to: CGPoint(x: 28.9700376, y: 63.3244248))
        path.addCurve(to: CGPoint(x: 66.2934036, y: 47.2476366), control1: CGPoint(x: 47.6273373, y: 55.1957357), control2: CGPoint(x: 60.0684594, y: 49.8368063))
        path.addCurve(to: CGPoint(x: 90.1672227, y: 38.528), control1: CGPoint(x: 84.0668845, y: 39.855031), control2: CGPoint(x: 87.7600616, y: 38.5708563))
        path.addCurve(to: CGPoint(x: 92.6472251, y: 39.2725385), control1: CGPoint(x: 90.6966555, y: 38.5191258), control2: CGPoint(x: 91.8804274, y: 38.6503351))
        path.addCurve(to: CGPoint(x: 93.5580865, y: 41.0057381), control1: CGPoint(x: 93.294694, y: 39.7979149), control2: CGPoint(x: 93.4728387, y: 40.5076237))
        path.addCurve(to: CGPoint(x: 93.6651041, y: 43.5252052), control1: CGPoint(x: 93.6433345, y: 41.5038525), control2: CGPoint(x: 93.7494885, y: 42.63857))
        path.addCurve(to: CGPoint(x: 86.4142057, y: 89.5379542), control1: CGPoint(x: 92.7019529, y: 53.6451182), control2: CGPoint(x: 88.5344133, y: 78.2034783))
        path.addCurve(to: CGPoint(x: 82.0403991, y: 96.0994568), control1: CGPoint(x: 85.5170662, y: 94.3339958), control2: CGPoint(x: 83.750571, y: 95.9420841))
        path.addCurve(to: CGPoint(x: 71.9018743, y: 91.2836143), control1: CGPoint(x: 78.3237996, y: 96.4414641), control2: CGPoint(x: 75.5015827, y: 93.6432685))
        path.addCurve(to: CGPoint(x: 57.6192095, y: 81.6896017), control1: CGPoint(x: 66.2690414, y: 87.5912212), control2: CGPoint(x: 63.0868492, y: 85.2926952))
        path.addCurve(to: CGPoint(x: 58.9976911, y: 71.4967761), control1: CGPoint(x: 51.3004058, y: 77.5256038), control2: CGPoint(x: 55.3966232, y: 75.2369981))
        path.addCurve(to: CGPoint(x: 76.6324771, y: 54.2720454), control1: CGPoint(x: 59.9401076, y: 70.5179421), control2: CGPoint(x: 76.3155302, y: 55.6232293))
        path.addCurve(to: CGPoint(x: 76.3346867, y: 53.1405352), control1: CGPoint(x: 76.6721165, y: 54.1030573), control2: CGPoint(x: 76.7089039, y: 53.4731496))
        path.addCurve(to: CGPoint(x: 75.0095933, y: 53.0121213), control1: CGPoint(x: 75.9604695, y: 52.8079208), control2: CGPoint(x: 75.4081573, y: 52.921662))
        path.addCurve(to: CGPoint(x: 48.0140228, y: 70.8551922), control1: CGPoint(x: 74.444641, y: 53.1403447), control2: CGPoint(x: 65.4461175, y: 59.0880351))
        path.addCurve(to: CGPoint(x: 41.0734751, y: 73.4188859), control1: CGPoint(x: 45.4598218, y: 72.6091037), control2: CGPoint(x: 43.1463059, y: 73.4636682))
        path.addCurve(to: CGPoint(x: 31.1249416, y: 71.0646282), control1: CGPoint(x: 38.7883453, y: 73.3695169), control2: CGPoint(x: 34.3926725, y: 72.1268388))
        path.addCurve(to: CGPoint(x: 24.208838, y: 66.8603276), control1: CGPoint(x: 27.1169366, y: 69.7617838), control2: CGPoint(x: 23.931454, y: 69.0729605))
        path.addCurve(to: CGPoint(x: 28.9700376, y: 63.3244248), control1: CGPoint(x: 24.3533167, y: 65.7078514), control2: CGPoint(x: 25.9403832, y: 64.5292172))
        path.closeSubpath()
        let size = min(rect.width, rect.height)
        return path.applying(CGAffineTransform(scaleX: size / 128, y: size / 128))
            .offsetBy(dx: rect.midX - size / 2, dy: rect.midY - size / 2)
    }
}
