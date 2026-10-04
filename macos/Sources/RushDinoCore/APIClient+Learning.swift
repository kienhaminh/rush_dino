import Foundation

extension APIClient {
    private static let systemLearningReviewsPath = "/api/learning-reviews"
    private static let learningLessonsPath = "/api/learning-lessons"

    private static func projectLearningReviewsPath(_ projectID: String) -> String {
        "/api/projects/\(pathSegment(projectID))/learning-reviews"
    }

    public func getProjectLearningReviews(projectID: String) async throws -> [LearningReview] {
        try await get(Self.projectLearningReviewsPath(projectID), as: LearningReviewList.self).items
    }

    public func analyzeProjectLearning(projectID: String) async throws -> LearningReview {
        try await send(
            "POST",
            Self.projectLearningReviewsPath(projectID),
            body: .object([:]),
            timeout: 90
        ).decode(as: LearningReview.self)
    }

    public func getSystemLearningReviews() async throws -> [LearningReview] {
        try await get(Self.systemLearningReviewsPath, as: LearningReviewList.self).items
    }

    public func analyzeSystemLearning() async throws -> LearningReview {
        try await send("POST", Self.systemLearningReviewsPath, body: .object([:]), timeout: 90)
            .decode(as: LearningReview.self)
    }

    public func getLearningLessons() async throws -> [LearningLesson] {
        try await get(Self.learningLessonsPath, as: LearningLessonList.self).items
    }

    public func createLearningLesson(reviewID: String, findingID: String, instruction: String) async throws -> LearningLesson {
        try await send(
            "POST",
            Self.learningLessonsPath,
            body: .object([
                "reviewId": .string(reviewID),
                "findingId": .string(findingID),
                "instruction": .string(instruction),
            ])
        ).decode(as: LearningLesson.self)
    }

    public func revokeLearningLesson(id: String) async throws -> LearningLesson {
        try await send("DELETE", "\(Self.learningLessonsPath)/\(Self.pathSegment(id))")
            .decode(as: LearningLesson.self)
    }
}

private extension JSONValue {
    func decode<T: Decodable>(as type: T.Type) throws -> T {
        try JSONDecoder().decode(type, from: JSONEncoder().encode(self))
    }
}
