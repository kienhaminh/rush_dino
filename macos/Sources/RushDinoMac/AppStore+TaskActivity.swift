import Foundation
import Observation
import RushDinoCore

/// The command task the Activity inspector opens on.
struct TaskActivityTarget: Identifiable {
    let id = UUID()
    var taskID: String
    var focusExecutionID: String?
}

extension AppStore {
    func openTaskActivity(taskID: String, executionID: String? = nil) {
        taskActivityTarget = TaskActivityTarget(taskID: taskID, focusExecutionID: executionID)
    }

    /// Leaves the inspector for the trace panel on the execution's span.
    func openExecutionTrace(traceID: String?, spanID: String?) {
        taskActivityTarget = nil
        traceTarget = TraceTarget(traceID: traceID, focusSpanID: spanID, scope: TraceQuery())
    }
}

/// One task's persisted events, read after the last cursor on open, on
/// every socket notice and on refresh, so a reconnect neither skips nor
/// repeats a step.
@MainActor
@Observable
final class TaskActivityInspector {
    let api: APIClient
    private(set) var timeline: CommandTimeline
    var selectedExecutionID: String?
    private(set) var inspection: ExecutionInspection?
    private(set) var artifact: ArtifactInspection?
    private(set) var loading = false
    private var pending = false
    private(set) var error: String?
    private(set) var detailError: String?

    init(api: APIClient, target: TaskActivityTarget) {
        self.api = api
        timeline = CommandTimeline(taskID: target.taskID)
        selectedExecutionID = target.focusExecutionID
    }

    /// A refresh asked for while one runs is run once more after it, so a
    /// notice that lands mid-read is not lost.
    func refresh() async {
        guard !loading else {
            pending = true
            return
        }
        loading = true
        defer { loading = false }
        do {
            repeat {
                pending = false
                var more = true
                while more {
                    let page = try await api.getTaskEvents(taskID: timeline.taskID, after: timeline.cursor)
                    timeline.apply(page)
                    more = page.hasMore && !page.events.isEmpty
                }
            } while pending
            error = nil
            if selectedExecutionID == nil {
                selectedExecutionID = timeline.roots.last?.id
            }
            await loadDetail()
        } catch {
            self.error = "Activity could not be loaded: \(error.localizedDescription)"
        }
    }

    func select(_ executionID: String) {
        guard executionID != selectedExecutionID else { return }
        selectedExecutionID = executionID
        artifact = nil
        Task { await loadDetail() }
    }

    func loadDetail() async {
        guard let id = selectedExecutionID else { return }
        do {
            let detail = try await api.getTaskExecution(taskID: timeline.taskID, executionID: id)
            guard id == selectedExecutionID else { return }
            inspection = detail
            detailError = nil
        } catch {
            guard id == selectedExecutionID else { return }
            detailError = "Execution detail could not be loaded: \(error.localizedDescription)"
        }
    }

    func openArtifact(_ artifactID: String) async {
        do {
            artifact = try await api.getTaskArtifact(taskID: timeline.taskID, artifactID: artifactID)
        } catch {
            detailError = "Artifact could not be loaded: \(error.localizedDescription)"
        }
    }

    func closeArtifact() {
        artifact = nil
    }
}
