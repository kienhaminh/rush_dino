import Foundation
import RushDinoCore

struct LearningReviewState {
    var reviews: [LearningReview] = []
    var isLoading = false
    var isAnalyzing = false
    var hasLoaded = false
    var error: String?
}

typealias ProjectLearningReviewState = LearningReviewState

extension AppStore {
    func learningReviewState(for context: LearningReviewContext) -> LearningReviewState {
        learningReviewsByScope[context] ?? LearningReviewState()
    }

    func loadProjectLearningReviews(_ projectID: String, forceRefresh: Bool = false) async {
        await loadLearningReviews(for: .project(projectID), forceRefresh: forceRefresh)
    }

    func loadSystemLearningReviews(forceRefresh: Bool = false) async {
        await loadLearningReviews(for: .system, forceRefresh: forceRefresh)
    }

    private func loadLearningReviews(for context: LearningReviewContext, forceRefresh: Bool) async {
        guard let api else { return }
        let current = learningReviewState(for: context)
        guard !current.isLoading, !current.isAnalyzing else { return }
        guard forceRefresh || (!current.hasLoaded && current.reviews.isEmpty) else { return }

        let requestID = UUID()
        learningReviewRequestIDs[context] = requestID
        var loading = current
        loading.isLoading = true
        loading.error = nil
        learningReviewsByScope[context] = loading

        do {
            let reviews: [LearningReview]
            switch context {
            case .system:
                reviews = try await api.getSystemLearningReviews()
            case .project(let projectID):
                reviews = try await api.getProjectLearningReviews(projectID: projectID)
            }
            guard learningReviewRequestIDs[context] == requestID else { return }
            guard reviews.allSatisfy({ $0.matches(context) }) else {
                throw LearningReviewError.scopeMismatch
            }
            var state = learningReviewState(for: context)
            state.reviews = reviews
            state.isLoading = false
            state.hasLoaded = true
            state.error = nil
            learningReviewsByScope[context] = state
        } catch {
            guard learningReviewRequestIDs[context] == requestID else { return }
            var state = learningReviewState(for: context)
            state.isLoading = false
            if Task.isCancelled {
                state.hasLoaded = false
            } else {
                state.hasLoaded = true
                state.error = "Learning review history could not be loaded: \(error.localizedDescription)"
            }
            learningReviewsByScope[context] = state
        }
    }

    func analyzeProjectLearning(_ projectID: String) async {
        await analyzeLearning(for: .project(projectID))
    }

    func analyzeSystemLearning() async {
        await analyzeLearning(for: .system)
    }

    private func analyzeLearning(for context: LearningReviewContext) async {
        guard let api else { return }
        let current = learningReviewState(for: context)
        guard !current.isLoading, !current.isAnalyzing else { return }

        let requestID = UUID()
        learningReviewRequestIDs[context] = requestID
        var analyzing = current
        analyzing.isAnalyzing = true
        analyzing.error = nil
        learningReviewsByScope[context] = analyzing

        do {
            let review: LearningReview
            switch context {
            case .system:
                review = try await api.analyzeSystemLearning()
            case .project(let projectID):
                review = try await api.analyzeProjectLearning(projectID: projectID)
            }
            guard learningReviewRequestIDs[context] == requestID else { return }
            guard review.matches(context) else { throw LearningReviewError.scopeMismatch }
            var state = learningReviewState(for: context)
            state.reviews.removeAll { $0.id == review.id }
            state.reviews.insert(review, at: 0)
            state.isAnalyzing = false
            state.hasLoaded = true
            state.error = nil
            learningReviewsByScope[context] = state
        } catch {
            guard learningReviewRequestIDs[context] == requestID else { return }
            var state = learningReviewState(for: context)
            state.isAnalyzing = false
            if Task.isCancelled {
                state.hasLoaded = false
            } else if let apiError = error as? APIError, apiError.statusCode == 409 {
                state.error = context.isSystem
                    ? "A system learning analysis is already running. Wait for it to finish before starting another."
                    : "A learning analysis is already running for this project. Wait for it to finish before starting another."
            } else {
                state.error = "Learning analysis could not be completed: \(error.localizedDescription)"
            }
            learningReviewsByScope[context] = state
        }
    }
}

private enum LearningReviewError: LocalizedError {
    case scopeMismatch

    var errorDescription: String? {
        "The server returned a learning review for a different scope."
    }
}

private extension LearningReview {
    func matches(_ context: LearningReviewContext) -> Bool {
        switch context {
        case .system:
            scope == .system && projectId == nil
        case .project(let projectID):
            scope == .project && projectId == projectID
        }
    }
}

private extension LearningReviewContext {
    var isSystem: Bool {
        if case .system = self { true } else { false }
    }
}
