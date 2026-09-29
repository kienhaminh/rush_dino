import Foundation
import RushDinoCore

extension AppStore {
    var activeLearningLessons: [LearningLesson] {
        learningLessons.filter(\.active)
    }

    func loadLearningLessons(forceRefresh: Bool = false) async {
        guard let api, !learningLessonsLoading, learningLessonPendingID == nil else { return }
        guard forceRefresh || !learningLessonsLoaded else { return }

        let requestID = UUID()
        learningLessonsRequestID = requestID
        learningLessonsLoading = true
        learningLessonsError = nil

        do {
            let lessons = try await api.getLearningLessons()
            guard learningLessonsRequestID == requestID else { return }
            learningLessons = lessons
            learningLessonsLoading = false
            learningLessonsLoaded = true
            learningLessonsError = nil
        } catch {
            guard learningLessonsRequestID == requestID else { return }
            learningLessonsLoading = false
            if !Task.isCancelled {
                learningLessonsLoaded = true
                learningLessonsError = "Shared lessons could not be loaded: \(error.localizedDescription)"
            }
        }
    }

    func approveLearningLesson(reviewID: String, findingID: String, instruction: String) async -> Bool {
        guard let api, learningLessonPendingID == nil else { return false }
        let requestID = UUID()
        learningLessonsRequestID = requestID
        learningLessonsLoading = false
        learningLessonPendingID = "finding:\(findingID)"
        learningLessonsError = nil

        do {
            let lesson = try await api.createLearningLesson(
                reviewID: reviewID,
                findingID: findingID,
                instruction: instruction
            )
            guard learningLessonsRequestID == requestID else { return false }
            storeLearningLesson(lesson)
            learningLessonsLoaded = true
            learningLessonsError = nil
            learningLessonPendingID = nil
            return true
        } catch {
            guard learningLessonsRequestID == requestID else { return false }
            learningLessonsError = "Shared lesson could not be approved: \(error.localizedDescription)"
            learningLessonPendingID = nil
            return false
        }
    }

    func revokeLearningLesson(id: String) async {
        guard let api, learningLessonPendingID == nil else { return }
        let requestID = UUID()
        learningLessonsRequestID = requestID
        learningLessonsLoading = false
        learningLessonPendingID = id
        learningLessonsError = nil

        do {
            let lesson = try await api.revokeLearningLesson(id: id)
            guard learningLessonsRequestID == requestID else { return }
            storeLearningLesson(lesson)
            learningLessonsLoaded = true
            learningLessonsError = nil
            learningLessonPendingID = nil
        } catch {
            guard learningLessonsRequestID == requestID else { return }
            learningLessonsError = "Shared lesson could not be revoked: \(error.localizedDescription)"
            learningLessonPendingID = nil
        }
    }

    private func storeLearningLesson(_ lesson: LearningLesson) {
        learningLessons.removeAll { $0.id == lesson.id }
        learningLessons.insert(lesson, at: 0)
    }
}
