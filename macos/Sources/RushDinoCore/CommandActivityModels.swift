import Foundation

public enum CommandEventKind: Hashable, Sendable, Decodable {
    case commandStarted, commandEffect, commandResult, executionState, scriptCall, artifactAvailable
    case approvalState, executionReconciled
    case taskState, verificationStarted, verificationCheck, verificationFinished
    case unknown(String)

    public init(rawValue: String) {
        switch rawValue {
        case "command.started": self = .commandStarted
        case "command.effect": self = .commandEffect
        case "command.result": self = .commandResult
        case "execution.state": self = .executionState
        case "script.call": self = .scriptCall
        case "artifact.available": self = .artifactAvailable
        case "approval.state": self = .approvalState
        case "execution.reconciled": self = .executionReconciled
        case "task.state": self = .taskState
        case "verification.started": self = .verificationStarted
        case "verification.check": self = .verificationCheck
        case "verification.finished": self = .verificationFinished
        default: self = .unknown(rawValue)
        }
    }

    public init(from decoder: Decoder) throws {
        self.init(rawValue: try decoder.singleValueContainer().decode(String.self))
    }

    public var label: String {
        switch self {
        case .commandStarted: "Command started"
        case .commandEffect: "Effect recorded"
        case .commandResult: "Command result"
        case .executionState: "Execution"
        case .scriptCall: "Script call"
        case .artifactAvailable: "Artifact"
        case .approvalState: "Approval"
        case .executionReconciled: "Reconciled"
        case .taskState: "Task"
        case .verificationStarted: "Verification started"
        case .verificationCheck: "Check"
        case .verificationFinished: "Verification finished"
        case .unknown(let raw):
            Self.sentence(raw.replacingOccurrences(of: ".", with: " ").replacingOccurrences(of: "_", with: " "))
        }
    }
}

extension CommandEventKind {
    static func sentence(_ text: String) -> String {
        text.prefix(1).uppercased() + text.dropFirst()
    }
}

/// One persisted step of a command task, in cursor order.
public struct CommandEvent: Decodable, Identifiable, Hashable, Sendable {
    public let cursor: Int
    public let kind: CommandEventKind
    public let executionId: String?
    public let parentExecutionId: String?
    public let invocationId: String?
    public let requestId: String?
    public let commandId: String?
    public let state: String?
    public let detail: JSONValue?
    public let traceId: String?
    public let spanId: String?
    public let createdAt: String

    public var id: Int { cursor }
}

public struct CommandTaskSummary: Decodable, Hashable, Sendable {
    public let taskId: String
    public let projectId: String
    public let conversationId: String
    public let runId: String
    public let state: String
    public let version: Int
    public let deadlineAt: String
    public let interruptedAt: String?
    public let traceId: String?

    public var lifecycle: TaskLifecycle { TaskLifecycle(state: state, interruptedAt: interruptedAt) }
}

/// What the operator is shown for a command task. A task succeeds only
/// through a passing verification, so `succeeded` reads "Verified"; an
/// interrupted task that has not settled is never shown as running.
public enum TaskLifecycle: Hashable, Sendable {
    case queued, running, awaitingApproval, awaitingAgent, verifying, cancelling
    case verified, failed, cancelled, expired, unknown, interrupted
    case other(String)

    public init(state: String, interruptedAt: String?) {
        if interruptedAt != nil, ["running", "awaiting_agent"].contains(state) {
            self = .interrupted
            return
        }
        switch state {
        case "queued": self = .queued
        case "running": self = .running
        case "awaiting_approval": self = .awaitingApproval
        case "awaiting_agent": self = .awaitingAgent
        case "verifying": self = .verifying
        case "cancel_requested": self = .cancelling
        case "succeeded": self = .verified
        case "failed": self = .failed
        case "cancelled": self = .cancelled
        case "expired": self = .expired
        case "unknown": self = .unknown
        default: self = .other(state)
        }
    }

    public var label: String {
        switch self {
        case .queued: "Queued"
        case .running: "Running"
        case .awaitingApproval: "Awaiting approval"
        case .awaitingAgent: "Awaiting agent"
        case .verifying: "Verifying"
        case .cancelling: "Cancelling"
        case .verified: "Verified"
        case .failed: "Failed"
        case .cancelled: "Cancelled"
        case .expired: "Expired"
        case .unknown: "Unknown outcome"
        case .interrupted: "Interrupted"
        case .other(let raw): CommandEventKind.sentence(raw.replacingOccurrences(of: "_", with: " "))
        }
    }

    public var isSettled: Bool {
        switch self {
        case .verified, .failed, .cancelled, .expired: true
        default: false
        }
    }

    public var isFailure: Bool {
        switch self {
        case .failed, .expired, .unknown, .interrupted: true
        default: false
        }
    }
}

/// One pinned check as a verification recorded it.
public struct VerificationCheck: Hashable, Sendable, Identifiable {
    public let checkId: String
    public let verificationId: String
    public let seq: Int
    public let evaluator: String?
    public let result: String
    public let executionId: String?
    public let exitCode: Int?
    public let evidenceArtifactId: String?

    public var id: String { checkId }
}

/// One `execution.verify` of the task, kept after a later attempt.
public struct VerificationRun: Hashable, Sendable, Identifiable {
    public let id: String
    public let taskVersion: Int?
    public let checksSha256: String?
    public let startedAt: String
    public fileprivate(set) var state = "running"
    public fileprivate(set) var outcome: String?
    public fileprivate(set) var taskState: String?
    public fileprivate(set) var receiptSha256: String?
    public fileprivate(set) var receiptArtifactId: String?
    public fileprivate(set) var finishedAt: String?
    public fileprivate(set) var checks: [VerificationCheck] = []

    public var passed: Bool { state == "passed" }

    public var outcomeLabel: String { outcome.map(Self.label(ofOutcome:)) ?? "Checking" }

    public static func label(ofOutcome code: String) -> String {
        switch code {
        case "verified": "Verified"
        case "checks_failed": "Checks failed"
        case "incomplete": "Incomplete"
        case "target_changed": "Target changed while checking"
        case "check_definition_changed": "Check definition changed"
        case "no_checks": "No checks pinned"
        case "verification_unavailable": "Verifier unavailable"
        case "expired": "Task deadline passed"
        case "interrupted": "Interrupted by a restart"
        case "task_changed": "Task changed while checking"
        default: CommandEventKind.sentence(code.replacingOccurrences(of: "_", with: " "))
        }
    }
}

public struct CommandEventPage: Decodable, Sendable {
    public let taskId: String
    public let task: CommandTaskSummary?
    public let events: [CommandEvent]
    public let nextCursor: Int
    public let hasMore: Bool
}

/// What the operator is shown for an execution. A stop, its cleanup and an
/// unconfirmed or unknown end stay distinct; only a confirmed stop is
/// "Cancelled".
public enum ExecutionLifecycle: Hashable, Sendable {
    case queued, running, awaitingApproval, stopRequested, cleaningUp
    case succeeded, failed, expired, cancelled, cleanupUnconfirmed, unknown
    case reconciled(String)
    case other(String)

    public init(state: String, cleanup: String?, stopRequestedAt: String?, outcome: String?) {
        let active = ["queued", "running", "cancel_requested"].contains(state)
        if let outcome {
            self = .reconciled(outcome)
        } else if state == "unknown" {
            self = .unknown
        } else if cleanup == "unconfirmed" {
            self = .cleanupUnconfirmed
        } else if state == "cancelled" {
            self = cleanup == "confirmed_stopped" ? .cancelled : .cleanupUnconfirmed
        } else if active && (stopRequestedAt != nil || state == "cancel_requested") {
            self = cleanup == "stopping" ? .cleaningUp : .stopRequested
        } else {
            switch state {
            case "queued": self = .queued
            case "running": self = .running
            case "awaiting_approval": self = .awaitingApproval
            case "succeeded": self = .succeeded
            case "failed": self = .failed
            case "expired": self = .expired
            default: self = .other(state)
            }
        }
    }

    public var label: String {
        switch self {
        case .queued: "Queued"
        case .running: "Running"
        case .awaitingApproval: "Awaiting approval"
        case .stopRequested: "Stop requested"
        case .cleaningUp: "Cleaning up"
        case .succeeded: "Succeeded"
        case .failed: "Failed"
        case .expired: "Expired"
        case .cancelled: "Cancelled"
        case .cleanupUnconfirmed: "Cleanup unconfirmed"
        case .unknown: "Unknown outcome"
        case .reconciled("abandoned_unknown"): "Abandoned (was unknown)"
        case .reconciled("confirmed_success"): "Reconciled: succeeded"
        case .reconciled("confirmed_failure"): "Reconciled: failed"
        case .reconciled(let raw): "Reconciled: " + raw.replacingOccurrences(of: "_", with: " ")
        case .other(let raw): CommandEventKind.sentence(raw.replacingOccurrences(of: "_", with: " "))
        }
    }

    /// Whether an owned process may still change state.
    public var mayStillAct: Bool {
        switch self {
        case .succeeded, .failed, .expired, .cancelled, .reconciled: false
        default: true
        }
    }

    public var isSettled: Bool { !mayStillAct }

    public var isFailure: Bool {
        switch self {
        case .failed, .expired, .cleanupUnconfirmed, .unknown: true
        case .reconciled(let outcome): outcome != "confirmed_success"
        default: false
        }
    }
}

/// What an invocation recorded it was about to change, kept even when the
/// invocation was interrupted before its result.
public struct RecordedEffect: Hashable, Sendable {
    public let kind: String
    public let workspaceId: String?
    public let path: String?
    public let oldDigest: String?
    public let newDigest: String?

    init?(_ value: JSONValue?) {
        guard let value, let kind = value["kind"]?.stringValue else { return nil }
        self.kind = kind
        workspaceId = value["workspaceId"]?.stringValue
        path = value["path"]?.stringValue
        oldDigest = value["oldDigest"]?.stringValue
        newDigest = value["newDigest"]?.stringValue
    }

    public var summary: String {
        let action = kind.replacingOccurrences(of: "_", with: " ")
        let digest = newDigest.map { " → \($0.prefix(12))" } ?? ""
        return [action, path].compactMap { $0 }.joined(separator: " ") + digest
    }
}

public struct ScriptCall: Hashable, Sendable, Identifiable {
    public let sequence: Int
    public let commandId: String
    public let status: String
    public let errorCode: String?
    public let childExecutionId: String?
    public let invocationId: String?
    public let replayed: Bool
    public let recovered: String?

    public var id: Int { sequence }
}

public struct ExecutionNode: Hashable, Sendable, Identifiable {
    public let id: String
    public let kind: String
    public let mode: String?
    public let state: String
    public let version: Int
    public let parentID: String?
    public let cleanup: String?
    public let stopReason: String?
    public let stopRequestedAt: String?
    public let outcome: String?
    public let exitCode: Int?
    public let exitSignal: Int?
    public let deadlineAt: String?
    public let policySha256: String?
    public let helperSha256: String?
    public let traceId: String?
    public let spanId: String?
    public let updatedAt: String
    public fileprivate(set) var calls: [ScriptCall] = []

    public var lifecycle: ExecutionLifecycle {
        ExecutionLifecycle(state: state, cleanup: cleanup, stopRequestedAt: stopRequestedAt, outcome: outcome)
    }

    static let terminal: Set<String> = ["succeeded", "failed", "expired", "cancelled", "unknown"]

    /// Seconds until the execution's deadline while it has not ended.
    public func remainingWait(now: Date = Date()) -> TimeInterval? {
        guard !Self.terminal.contains(state), let deadlineAt,
              let deadline = CommandTimeline.date(deadlineAt) else { return nil }
        return max(0, deadline.timeIntervalSince(now).rounded())
    }
}

/// A task's events applied in cursor order; a repeated or older page
/// changes nothing.
public struct CommandTimeline: Sendable {
    public let taskID: String
    public private(set) var cursor = 0
    public private(set) var events: [CommandEvent] = []
    public private(set) var task: CommandTaskSummary?
    private var nodes: [String: ExecutionNode] = [:]
    private var order: [String] = []
    private var effects: [String: RecordedEffect] = [:]
    public private(set) var verifications: [VerificationRun] = []

    public init(taskID: String) {
        self.taskID = taskID
    }

    @discardableResult
    public mutating func apply(_ page: CommandEventPage) -> Bool {
        guard page.taskId == taskID else { return false }
        var changed = false
        if let summary = page.task, summary != task {
            task = summary
            changed = true
        }
        for event in page.events.sorted(by: { $0.cursor < $1.cursor }) where event.cursor > cursor {
            events.append(event)
            cursor = event.cursor
            ingest(event)
            changed = true
        }
        return changed
    }

    private mutating func ingest(_ event: CommandEvent) {
        switch event.kind {
        case .commandEffect, .commandResult:
            if let invocation = event.invocationId, let effect = RecordedEffect(event.detail?["effect"]) {
                effects[invocation] = effect
            }
        case .executionState:
            guard let id = event.executionId else { return }
            let detail = event.detail
            let previous = nodes[id]
            var node = ExecutionNode(
                id: id,
                kind: detail?["kind"]?.stringValue ?? previous?.kind ?? "process",
                mode: detail?["mode"]?.stringValue,
                state: event.state ?? detail?["state"]?.stringValue ?? "unknown",
                version: detail?["version"]?.intValue ?? 0,
                parentID: event.parentExecutionId ?? previous?.parentID,
                cleanup: detail?["cleanup"]?.stringValue,
                stopReason: detail?["stopReason"]?.stringValue,
                stopRequestedAt: detail?["stopRequestedAt"]?.stringValue,
                outcome: detail?["outcome"]?.stringValue,
                exitCode: detail?["exitCode"]?.intValue,
                exitSignal: detail?["exitSignal"]?.intValue,
                deadlineAt: detail?["deadlineAt"]?.stringValue,
                policySha256: detail?["policySha256"]?.stringValue,
                helperSha256: detail?["helperSha256"]?.stringValue,
                traceId: event.traceId ?? previous?.traceId,
                spanId: event.spanId ?? previous?.spanId,
                updatedAt: event.createdAt
            )
            node.calls = previous?.calls ?? []
            if previous == nil { order.append(id) }
            nodes[id] = node
        case .scriptCall:
            guard let script = event.parentExecutionId, let detail = event.detail,
                  let sequence = detail["sequence"]?.intValue else { return }
            let call = ScriptCall(
                sequence: sequence,
                commandId: detail["commandId"]?.stringValue ?? event.commandId ?? "",
                status: detail["status"]?.stringValue ?? event.state ?? "",
                errorCode: detail["errorCode"]?.stringValue,
                childExecutionId: detail["childExecutionId"]?.stringValue,
                invocationId: detail["invocationId"]?.stringValue,
                replayed: detail["replayed"]?.boolValue ?? false,
                recovered: detail["recovered"]?.stringValue
            )
            guard var node = nodes[script] else { return }
            node.calls.removeAll { $0.sequence == sequence }
            node.calls.append(call)
            node.calls.sort { $0.sequence < $1.sequence }
            nodes[script] = node
        case .verificationStarted:
            guard let id = event.detail?["verificationId"]?.stringValue,
                  !verifications.contains(where: { $0.id == id }) else { return }
            verifications.append(VerificationRun(
                id: id,
                taskVersion: event.detail?["taskVersion"]?.intValue,
                checksSha256: event.detail?["checksSha256"]?.stringValue,
                startedAt: event.createdAt
            ))
        case .verificationCheck:
            guard let detail = event.detail, let id = detail["verificationId"]?.stringValue,
                  let checkID = detail["checkId"]?.stringValue,
                  let index = verifications.firstIndex(where: { $0.id == id }) else { return }
            let check = VerificationCheck(
                checkId: checkID,
                verificationId: id,
                seq: detail["seq"]?.intValue ?? 0,
                evaluator: detail["evaluator"]?.stringValue,
                result: event.state ?? detail["result"]?.stringValue ?? "running",
                executionId: event.executionId,
                exitCode: detail["exitCode"]?.intValue,
                evidenceArtifactId: detail["evidenceArtifactId"]?.stringValue
            )
            verifications[index].checks.removeAll { $0.checkId == checkID }
            verifications[index].checks.append(check)
            verifications[index].checks.sort { $0.seq < $1.seq }
        case .verificationFinished:
            guard let detail = event.detail, let id = detail["verificationId"]?.stringValue,
                  let index = verifications.firstIndex(where: { $0.id == id }) else { return }
            verifications[index].state = event.state ?? "failed"
            verifications[index].outcome = detail["outcome"]?.stringValue
            verifications[index].taskState = detail["taskState"]?.stringValue
            verifications[index].receiptSha256 = detail["receiptSha256"]?.stringValue
            verifications[index].receiptArtifactId = detail["receiptArtifactId"]?.stringValue
            verifications[index].finishedAt = event.createdAt
        default:
            break
        }
    }

    /// The pinned check an execution ran for, when it was a check.
    public func check(ofExecution id: String) -> VerificationCheck? {
        verifications.flatMap(\.checks).last { $0.executionId == id }
    }

    /// Every task lifecycle change, oldest first.
    public var taskHistory: [CommandEvent] { events.filter { $0.kind == .taskState } }

    public func execution(_ id: String) -> ExecutionNode? { nodes[id] }

    public func effect(ofInvocation id: String) -> RecordedEffect? { effects[id] }

    public var executions: [ExecutionNode] { order.compactMap { nodes[$0] } }

    /// Executions without a known parent, including children whose parent
    /// is not in the feed.
    public var roots: [ExecutionNode] {
        executions.filter { node in node.parentID.map { nodes[$0] == nil } ?? true }
    }

    public func children(of id: String) -> [ExecutionNode] {
        executions.filter { $0.parentID == id }
    }

    /// Calls that failed themselves or whose execution ended badly, even
    /// when the script reported success.
    public func failedChildren(of id: String) -> [ScriptCall] {
        let failedStates: Set<String> = ["failed", "expired", "cancelled", "unknown"]
        return (nodes[id]?.calls ?? []).filter { call in
            call.status == "failed"
                || call.childExecutionId.flatMap { nodes[$0]?.state }.map(failedStates.contains) == true
        }
    }

    /// Every lifecycle step of one execution, including reconciliations.
    public func history(of id: String) -> [CommandEvent] {
        events.filter {
            $0.executionId == id && ($0.kind == .executionState || $0.kind == .executionReconciled)
        }
    }

    public func artifacts(of id: String) -> [CommandEvent] {
        events.filter { $0.kind == .artifactAvailable && $0.parentExecutionId == id }
    }

    static func date(_ text: String) -> Date? {
        let fractional = ISO8601DateFormatter()
        fractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return fractional.date(from: text) ?? ISO8601DateFormatter().date(from: text)
    }
}

/// `GET /api/commands/v1/tasks/:task/executions/:execution`.
public struct ExecutionInspection: Decodable, Sendable {
    public let taskId: String
    public let execution: JSONValue
    public let parentExecutionId: String?
    public let trace: TraceLink?
    public let artifacts: [JSONValue]
    public let reconciliations: [JSONValue]

    public struct TraceLink: Decodable, Sendable, Hashable {
        public let traceId: String?
        public let spanId: String?
    }
}

/// `GET /api/commands/v1/tasks/:task/artifacts/:artifact`.
public struct ArtifactInspection: Decodable, Sendable {
    public let taskId: String
    public let artifact: JSONValue
    public let content: String
    public let contentEncoding: String
    public let truncated: Bool
    public let nextOffsetBytes: Int?
}

/// The parts of a `command` tool result an operator acts on.
public struct CommandStepSummary: Hashable, Sendable {
    public let commandId: String?
    public let status: String
    public let executionId: String?
    public let taskId: String?
    public let errorCode: String?

    public init?(result: String?) {
        guard let result, result.first == "{" else { return nil }
        let envelope = JSONValue.parse(Data(result.utf8))
        guard let status = envelope["status"]?.stringValue else { return nil }
        self.status = status
        commandId = envelope["commandId"]?.stringValue
        executionId = envelope["executionId"]?.stringValue
        taskId = envelope["trace"]?["taskId"]?.stringValue
        errorCode = envelope["error"]?["code"]?.stringValue
    }
}
