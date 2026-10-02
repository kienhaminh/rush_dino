import AppKit
import SwiftUI

struct AppIcon: View {
    enum Name: String, CaseIterable {
        case search, chat, plans, auto, agents, brain, metrics, exp
        case machine, plus, settings, side, panelR, chevD, chevR, power
        case hand, check, up, pause, stop, pen, refresh, grid
        case list, chip, circle, minus, play, expand, chevU, folder
        case doc, pin, x, arrowL, copy, trace, user, wrench
        case braces, term, key, shield, sparkle, trash, cloud, memory
        case disk, ext, dots, lock, chevL, down, arrowR, arrowNE
        case arrowNW, arrowTurn, checkCircle, warning, info, graph, mic, waveform
        case paperclip, telegram, trophy, thumbsDown, filter, globe, calendar, history
        case dollar, dot, xCircle, pauseCircle, questionFolder, select
    }

    let name: Name
    var size: CGFloat = 16

    init(_ name: Name, size: CGFloat = 16) {
        self.name = name
        self.size = size
    }

    var body: some View {
        Image(nsImage: Self.images[name]!)
            .renderingMode(.template)
            .resizable()
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }

    private static let images: [Name: NSImage] = Dictionary(uniqueKeysWithValues: Name.allCases.map { name in
        let svg = #"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">"# + name.path + "</svg>"
        return (name, NSImage(data: Data(svg.utf8))!)
    })
}
