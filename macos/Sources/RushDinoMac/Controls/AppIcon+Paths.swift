extension AppIcon.Name {
    var path: String {
        switch self {
        case .search: #"<circle cx="7" cy="7" r="4.5"/><path d="m10.5 10.5 3 3"/>"#
        case .chat: #"<path d="M3 4.5A1.5 1.5 0 0 1 4.5 3h7A1.5 1.5 0 0 1 13 4.5v5a1.5 1.5 0 0 1-1.5 1.5H7.2L4.2 13.4V11A1.5 1.5 0 0 1 3 9.5z"/>"#
        case .plans: #"<circle cx="4.5" cy="3.5" r="1.5"/><circle cx="4.5" cy="12.5" r="1.5"/><circle cx="11.5" cy="8" r="1.5"/><path d="M4.5 5v6M4.5 8h5.5"/>"#
        case .auto: #"<circle cx="8" cy="8" r="5.5"/><path d="M8 5v3l2 1.5"/>"#
        case .agents: #"<circle cx="6" cy="6" r="2.2"/><path d="M2 13c.4-2.3 2-3.5 4-3.5s3.6 1.2 4 3.5"/><circle cx="11.5" cy="6.5" r="1.7"/><path d="M11.5 9.8c1.5 0 2.5.9 2.8 2.6"/>"#
        case .brain: #"<path d="M6 3.2A2.2 2.2 0 0 0 3.8 5.4c-1 .4-1.5 1.3-1.3 2.3.1.7.5 1.2 1 1.5-.1 1.2.7 2.2 1.9 2.3A2 2 0 0 0 8 12.8V3.6A1.6 1.6 0 0 0 6 3.2zM10 3.2a2.2 2.2 0 0 1 2.2 2.2c1 .4 1.5 1.3 1.3 2.3-.1.7-.5 1.2-1 1.5.1 1.2-.7 2.2-1.9 2.3A2 2 0 0 1 8 12.8V3.6A1.6 1.6 0 0 1 10 3.2z"/>"#
        case .metrics: #"<path d="M3 13V8M6.5 13V3.5M10 13V6.5M13.5 13V9.5"/>"#
        case .exp: #"<path d="M6.5 2.5h3M7 2.5v4L3.5 12.3a1 1 0 0 0 .9 1.5h7.2a1 1 0 0 0 .9-1.5L9 6.5v-4"/><path d="M5 10h6"/>"#
        case .machine: #"<rect x="2" y="3" width="12" height="8" rx="1.5"/><path d="M6 13.5h4M8 11v2.5"/>"#
        case .plus: #"<path d="M8 3.5v9M3.5 8h9"/>"#
        case .settings: #"<path d="M3 5h6M12 5h1M3 11h1M7 11h6"/><circle cx="10.5" cy="5" r="1.5"/><circle cx="5.5" cy="11" r="1.5"/>"#
        case .side: #"<rect x="2" y="3" width="12" height="10" rx="2"/><path d="M6 3v10"/>"#
        case .panelR: #"<rect x="2" y="3" width="12" height="10" rx="2"/><path d="M10 3v10"/>"#
        case .chevD: #"<path d="m4.5 6.5 3.5 3.5 3.5-3.5"/>"#
        case .chevR: #"<path d="m6.5 4.5 3.5 3.5-3.5 3.5"/>"#
        case .power: #"<path d="M8 2.5v5"/><path d="M4.6 4.6a5 5 0 1 0 6.8 0"/>"#
        case .hand: #"<path d="M5.5 8V4a1 1 0 0 1 2 0v3M7.5 6.5V3.2a1 1 0 0 1 2 0V7M9.5 6.5a1 1 0 0 1 2 0V10a4 4 0 0 1-4 4H7a3.5 3.5 0 0 1-2.8-1.4L2.7 10.5a1 1 0 0 1 1.6-1.2L5.5 10.5"/>"#
        case .check: #"<path d="m3.5 8.5 3 3 6-7"/>"#
        case .up: #"<path d="M8 13V3.5M4 7l4-3.5L12 7"/>"#
        case .pause: #"<path d="M5.5 3.5v9M10.5 3.5v9"/>"#
        case .stop: #"<rect x="4" y="4" width="8" height="8" rx="1.5"/>"#
        case .pen: #"<path d="m3 13 .6-3L11 2.6a1.4 1.4 0 0 1 2 2L5.6 12z"/>"#
        case .refresh: #"<path d="M13 8a5 5 0 1 1-1.6-3.7M13 2.5v3h-3"/>"#
        case .grid: #"<rect x="2.5" y="2.5" width="4.5" height="4.5" rx="1"/><rect x="9" y="2.5" width="4.5" height="4.5" rx="1"/><rect x="2.5" y="9" width="4.5" height="4.5" rx="1"/><rect x="9" y="9" width="4.5" height="4.5" rx="1"/>"#
        case .list: #"<path d="M3 4.5h10M3 8h10M3 11.5h10"/>"#
        case .chip: #"<rect x="4" y="4" width="8" height="8" rx="1.5"/><path d="M6.5 1.5v2.5M9.5 1.5v2.5M6.5 12v2.5M9.5 12v2.5M1.5 6.5H4M1.5 9.5H4M12 6.5h2.5M12 9.5h2.5"/>"#
        case .circle: #"<circle cx="8" cy="8" r="5"/>"#
        case .minus: #"<path d="M3.5 8h9"/>"#
        case .play: #"<path d="M5.5 3.5v9l7-4.5z"/>"#
        case .expand: #"<path d="M9.5 2.5h4v4M13.5 2.5l-5 5M6.5 13.5h-4v-4M2.5 13.5l5-5"/>"#
        case .chevU: #"<path d="m4.5 9.5 3.5-3.5 3.5 3.5"/>"#
        case .folder: #"<path d="M2 4.5A1.5 1.5 0 0 1 3.5 3H6l1.5 1.5h5A1.5 1.5 0 0 1 14 6v5.5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 11.5z"/>"#
        case .doc: #"<path d="M4 2.5h5l3 3v8H4z"/><path d="M9 2.5v3h3M6 8.5h4M6 11h4"/>"#
        case .pin: #"<path d="M6 2.5h4l-.5 4 2 2.5H4.5l2-2.5zM8 9v4.5"/>"#
        case .x: #"<path d="m4.5 4.5 7 7M11.5 4.5l-7 7"/>"#
        case .arrowL: #"<path d="M13 8H3.5M7.5 4 3.5 8l4 4"/>"#
        case .copy: #"<rect x="5.5" y="5.5" width="8" height="8" rx="1.5"/><path d="M10.5 5.5V4A1.5 1.5 0 0 0 9 2.5H4A1.5 1.5 0 0 0 2.5 4v5A1.5 1.5 0 0 0 4 10.5h1.5"/>"#
        case .trace: #"<path d="M3 4h5M6 8h6M9 12h4"/>"#
        case .user: #"<circle cx="8" cy="5.5" r="2.5"/><path d="M3 13.5c.5-2.6 2.4-4 5-4s4.5 1.4 5 4"/>"#
        case .wrench: #"<path d="M10.5 2.5a3 3 0 0 0-2.8 4L2.8 11.4a1.4 1.4 0 0 0 2 2L9.7 8.5a3 3 0 0 0 4-2.8L11.6 7.8 9.5 5.7z"/>"#
        case .braces: #"<path d="M6 3C4.5 3 4.5 4 4.5 5.2S4.5 7 3 8c1.5 1 1.5 1.8 1.5 2.8S4.5 13 6 13M10 3c1.5 0 1.5 1 1.5 2.2S11.5 7 13 8c-1.5 1-1.5 1.8-1.5 2.8S11.5 13 10 13"/>"#
        case .term: #"<rect x="2" y="3" width="12" height="10" rx="2"/><path d="m5.5 6.5 2 1.5-2 1.5M9 10h2.5"/>"#
        case .key: #"<circle cx="5.5" cy="10.5" r="2.5"/><path d="m7.4 8.6 5.6-5.6M11 5l1.5 1.5M9.5 6.5 11 8"/>"#
        case .shield: #"<path d="M8 2 3 4v4c0 3 2 5 5 6 3-1 5-3 5-6V4z"/><path d="m6 8 1.5 1.5L10.5 6.5"/>"#
        case .sparkle: #"<path d="M7 2.5 8.2 6 11.5 7.2 8.2 8.4 7 12 5.8 8.4 2.5 7.2 5.8 6z"/><path d="M12 2v3M10.5 3.5h3"/>"#
        case .trash: #"<path d="M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.5 8h6l.5-8M7 7v3.5M9 7v3.5"/>"#
        case .cloud: #"<path d="M4.5 12a2.5 2.5 0 0 1-.4-4.97A3.5 3.5 0 0 1 10.8 5.6 2.9 2.9 0 0 1 11.5 12z"/>"#
        case .memory: #"<rect x="2" y="5" width="12" height="6" rx="1"/><path d="M5 11v2M8 11v2M11 11v2M5 5V3M8 5V3M11 5V3"/>"#
        case .disk: #"<rect x="2.5" y="8" width="11" height="5" rx="1.5"/><path d="M2.5 8l1.8-4.5h7.4L13.5 8M10.5 10.5h.01"/>"#
        case .ext: #"<path d="M9.5 2.5h4v4M13.5 2.5 8 8M7 3.5H4A1.5 1.5 0 0 0 2.5 5v7A1.5 1.5 0 0 0 4 13.5h7a1.5 1.5 0 0 0 1.5-1.5V9"/>"#
        case .dots: #"<circle cx="3.5" cy="8" r=".6"/><circle cx="8" cy="8" r=".6"/><circle cx="12.5" cy="8" r=".6"/>"#
        case .lock: #"<rect x="3.5" y="7" width="9" height="6.5" rx="1.5"/><path d="M5.5 7V5.2a2.5 2.5 0 0 1 5 0V7"/>"#
        case .chevL: #"<path d="m9.5 4.5-3.5 3.5 3.5 3.5"/>"#
        case .down: #"<path d="M8 3v9.5M4 9l4 3.5L12 9"/>"#
        case .arrowR: #"<path d="M3 8h9.5M8.5 4l4 4-4 4"/>"#
        case .arrowNE: #"<path d="M4 12 12 4M5 4h7v7"/>"#
        case .arrowNW: #"<path d="m12 12-8-8M11 4H4v7"/>"#
        case .arrowTurn: #"<path d="M3.5 3v4A2 2 0 0 0 5.5 9h7M9.5 6l3 3-3 3"/>"#
        case .checkCircle: #"<circle cx="8" cy="8" r="6.25"/><path d="m5.3 8.2 1.9 1.9 3.6-3.9"/>"#
        case .warning: #"<path d="m7.1 2.7-5.6 9.6a1 1 0 0 0 .9 1.5h11.2a1 1 0 0 0 .9-1.5L8.9 2.7a1 1 0 0 0-1.8 0zM8 6v3M8 11.3v.1"/>"#
        case .info: #"<circle cx="8" cy="8" r="6"/><path d="M8 7v4M8 4.7v.1"/>"#
        case .graph: #"<circle cx="8" cy="3.5" r="1.75"/><circle cx="3.5" cy="12" r="1.75"/><circle cx="12.5" cy="12" r="1.75"/><path d="m7.1 5-2.7 5.5M8.9 5l2.7 5.5M5.3 12h5.4"/>"#
        case .mic: #"<rect x="5.5" y="2" width="5" height="8" rx="2.5"/><path d="M3.5 7.5v.5a4.5 4.5 0 0 0 9 0v-.5M8 12.5V15M5.5 15h5"/>"#
        case .waveform: #"<path d="M2 6v4M5 3v10M8 1.5v13M11 4v8M14 6v4"/>"#
        case .paperclip: #"<path d="m5.5 8.5 4-4a1.75 1.75 0 0 1 2.5 2.5l-5.2 5.2a3 3 0 0 1-4.2-4.2l5.5-5.5a4 4 0 0 1 5.7 5.7l-5 5"/>"#
        case .telegram: #"<path d="m2 7 12-5-4 12-3-4-5-3zM7 10l7-8"/>"#
        case .trophy: #"<path d="M5 2.5h6V7a3 3 0 0 1-6 0zM5 4H2.5v2a3 3 0 0 0 3 3M11 4h2.5v2a3 3 0 0 1-3 3M8 10v3.5M5 13.5h6"/>"#
        case .thumbsDown: #"<path d="M10 3.5H4a1.5 1.5 0 0 0-1.5 1.3L2 8a1.5 1.5 0 0 0 1.5 1.8H6L5.5 13a1 1 0 0 0 1.8.7L10 10V3.5zM10 3.5h3v6h-3"/>"#
        case .filter: #"<path d="M2.5 4h11M4.5 8h7M6.5 12h3"/>"#
        case .globe: #"<circle cx="8" cy="8" r="6"/><ellipse cx="8" cy="8" rx="2.5" ry="6"/><path d="M2 8h12"/>"#
        case .calendar: #"<rect x="2.5" y="3.5" width="11" height="10" rx="1.5"/><path d="M5 2v3M11 2v3M2.5 7h11M5.5 10h2M10 10h.1"/>"#
        case .history: #"<path d="M2.5 7a5.5 5.5 0 1 1 1 4M2.5 3.5V7H6M8 5v3l2 1.5"/>"#
        case .dollar: #"<circle cx="8" cy="8" r="6"/><path d="M10 5.5H7a1.5 1.5 0 0 0 0 3h2a1.5 1.5 0 0 1 0 3H6M8 4v8"/>"#
        case .dot: #"<circle cx="8" cy="8" r="2.5" fill="black" stroke="none"/>"#
        case .xCircle: #"<circle cx="8" cy="8" r="6"/><path d="m5.8 5.8 4.4 4.4M10.2 5.8l-4.4 4.4"/>"#
        case .pauseCircle: #"<circle cx="8" cy="8" r="6"/><path d="M6 5.5v5M10 5.5v5"/>"#
        case .questionFolder: #"<path d="M2 4.5A1.5 1.5 0 0 1 3.5 3H6l1.5 1.5h5A1.5 1.5 0 0 1 14 6v5.5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 11.5zM6.8 7.5a1.3 1.3 0 0 1 2.6 0c0 1-1.4 1-1.4 2M8 11v.1"/>"#
        case .select: #"<path d="m5.5 5.5 2.5-3 2.5 3M5.5 10.5l2.5 3 2.5-3"/>"#
        }
    }
}
