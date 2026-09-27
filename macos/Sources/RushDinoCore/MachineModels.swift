import Foundation

/// `machine.status`: host load, memory, disk, top processes and cache sizes.
public struct MachineStatus: Decodable, Equatable, Sendable {
    public let collectedAt: String
    public let host: MachineHost
    public let memory: MachineMemory?
    public let disk: MachineDisk?
    public let processes: MachineProcesses
    public let cleanupTargets: [CleanupTarget]

    public var reclaimableBytes: Int64 {
        cleanupTargets.reduce(0) { $0 + $1.sizeBytes }
    }
}

public struct MachineHost: Decodable, Equatable, Sendable {
    public let os: String
    public let cores: Int
    public let loadAverage: [Double]?
    public let uptimeSecs: Int64?

    /// One-minute load per core; above 1 means work is queuing for the CPU.
    public var loadPerCore: Double? {
        guard let first = loadAverage?.first, cores > 0 else { return nil }
        return first / Double(cores)
    }
}

public struct MachineMemory: Decodable, Equatable, Sendable {
    public let totalBytes: Int64
    public let usedBytes: Int64

    public var fraction: Double { totalBytes > 0 ? Double(usedBytes) / Double(totalBytes) : 0 }
}

public struct MachineDisk: Decodable, Equatable, Sendable {
    public let path: String
    public let totalBytes: Int64
    public let availableBytes: Int64

    public var usedFraction: Double {
        totalBytes > 0 ? Double(totalBytes - availableBytes) / Double(totalBytes) : 0
    }
}

public struct MachineProcesses: Decodable, Equatable, Sendable {
    public let topCpu: [MachineProcess]
    public let topMemory: [MachineProcess]
}

public struct MachineProcess: Decodable, Equatable, Sendable, Identifiable {
    public let pid: Int
    public let name: String
    public let cpuPercent: Double
    public let memoryBytes: Int64

    public var id: Int { pid }
}

public struct CleanupTarget: Decodable, Equatable, Sendable, Identifiable {
    public let id: String
    public let label: String
    public let path: String
    public let description: String
    public let state: String
    public let reason: String?
    public let sizeBytes: Int64
    public let entries: Int
    public let largest: [CleanupEntry]

    public var cleanable: Bool { (state == "ok" || state == "partial") && entries > 0 }
}

public struct CleanupEntry: Decodable, Equatable, Sendable {
    public let name: String
    public let sizeBytes: Int64
}

/// `machine.cleanup`: what one emptied cache folder freed.
public struct CleanupResult: Decodable, Equatable, Sendable {
    public let targetId: String
    public let freedBytes: Int64
    public let removedEntries: Int
    public let failedEntries: Int
    public let errors: [CleanupError]
}

public struct CleanupError: Decodable, Equatable, Sendable {
    public let name: String
    public let message: String
}

/// The command envelope; only `data` of a succeeded result is decoded.
struct CommandEnvelope<T: Decodable>: Decodable {
    let status: String
    let data: T?
}

/// `machine.scan` progress, and the state of the last whole-disk walk.
public struct DiskScanStatus: Decodable, Equatable, Sendable {
    public let state: String
    public let root: String
    public let startedAt: String?
    public let finishedAt: String?
    public let entries: Int64
    public let bytes: Int64
    public let unreadable: Int64
    public let error: String?

    public var scanning: Bool { state == "scanning" }
}

/// `machine.usage`: one folder of the last scan, children largest first.
public struct DiskUsageListing: Decodable, Equatable, Sendable {
    public let scan: DiskScanStatus
    public let path: String
    public let sizeBytes: Int64
    public let items: Int64
    public let children: [DiskUsageEntry]
    public let unaccountedBytes: Int64?
}

public struct DiskUsageEntry: Decodable, Equatable, Sendable, Identifiable {
    public let name: String
    public let kind: String
    public let sizeBytes: Int64
    public let items: Int64

    public var id: String { kind == "group" ? "\u{0}group" : name }
    public var isFolder: Bool { kind == "dir" }
}
