import AppKit
import Foundation
import RushDinoCore
import SwiftUI

func learningRoundTrip(_ api: APIClient) async throws {
    let project = try await api.createProject(CreateProjectRequest(name: "Learning smoke"))
    let detail = try await api.getProject(project.id)
    guard detail.project.id == project.id, detail.conversations.isEmpty else {
        throw APIError(message: "learning: new Project did not load through the project detail API")
    }
    let before = try await api.getProjectLearningReviews(projectID: project.id)
    guard before.isEmpty else {
        throw APIError(message: "learning: a new Project already has reports")
    }
    let report = try await api.analyzeProjectLearning(projectID: project.id)
    guard report.projectId == project.id, report.analyzedEpisodes == 0, report.findings.isEmpty else {
        throw APIError(message: "learning: empty Project produced analyzed work or findings")
    }
    let saved = try await api.getProjectLearningReviews(projectID: project.id)
    guard saved.contains(where: { $0.id == report.id }) else {
        throw APIError(message: "learning: completed report was not saved")
    }
    do {
        _ = try await api.getProjectLearningReviews(projectID: "missing-learning-project")
        throw APIError(message: "learning: unknown Project was accepted")
    } catch let error as APIError where error.statusCode == 404 {
    }
    let systemReports = try await api.getSystemLearningReviews()
    guard systemReports.allSatisfy({ $0.scope == .system && $0.projectId == nil }),
          !systemReports.contains(where: { $0.id == report.id }) else {
        throw APIError(message: "learning: system and Project histories mixed")
    }
    guard try await api.getLearningLessons().isEmpty else {
        throw APIError(message: "learning: analysis unexpectedly activated shared guidance")
    }
    print("smoke: Learning API decoded; scopes isolated; no lesson activated by analysis")
}

@MainActor
func renderLearningArtifact() throws {
    guard let path = ProcessInfo.processInfo.environment["RUSHDINO_LEARNING_ARTIFACT"] else { return }
    struct Artifact: Decodable {
        let review: LearningReview
        let lessons: [LearningLesson]?
    }
    let url = URL(fileURLWithPath: path)
    let artifact = try JSONDecoder().decode(Artifact.self, from: Data(contentsOf: url))
    let report = artifact.review
    guard report.analyzedEpisodes >= 2, report.findings.contains(where: { $0.eligible }) else {
        throw APIError(message: "learning: screenshot artifact lacks corroborated evidence")
    }
    let store = AppStore()
    store.launching = false
    var state = ProjectLearningReviewState()
    state.reviews = [report]
    let context: LearningReviewContext = report.projectId.map { .project($0) } ?? .system
    store.learningReviewsByScope[context] = state
    store.learningLessons = artifact.lessons ?? []
    for (name, scheme, appearance) in [
        ("dark", ColorScheme.dark, NSAppearance.Name.darkAqua),
        ("light", ColorScheme.light, NSAppearance.Name.aqua),
    ] {
        let opened = LearningPreview(
            showsCoverage: true,
            expandedFindingID: report.findings.first(where: { $0.eligible })?.id,
            showsEvidence: true,
            showsLessons: true
        )
        for (suffix, preview) in [("", LearningPreview?.none), ("expanded.", opened)] {
            let content: AnyView
            if let projectID = report.projectId {
                content = preview == nil
                    ? AnyView(ProjectLearningSection(store: store, projectID: projectID))
                    : AnyView(LearningReportView(review: report, openTrace: { _ in }, preview: preview))
            } else {
                content = AnyView(SystemLearningView(store: store, preview: preview).frame(height: 1000))
            }
            let root = content
                .padding(24)
                .frame(width: 900, alignment: .topLeading)
                .background(Theme.canvas)
                .foregroundStyle(Theme.text)
                .tint(Theme.accent)
                .controlKit()
                .environment(\.colorScheme, scheme)
            let output = url.deletingPathExtension().appendingPathExtension("\(suffix)\(name).png")
            try snapshot(root, appearance: appearance, size: nil, to: output)
            print("smoke: learning review screenshot \(output.path)")
        }
        if let finding = report.findings.first(where: { $0.eligible }) {
            let evidence = VStack(alignment: .leading, spacing: 12) {
                Text(finding.title).font(.headline)
                ForEach(Array(finding.evidence.enumerated()), id: \.offset) { _, item in
                    LearningEvidenceView(evidence: item, showsSource: true, openTrace: { _ in })
                }
            }
            .padding(24)
            .frame(width: 900, alignment: .topLeading)
            .background(Theme.canvas)
            .foregroundStyle(Theme.text)
            .tint(Theme.accent)
            .controlKit()
            .environment(\.colorScheme, scheme)
            let detail = url.deletingPathExtension().appendingPathExtension("evidence.\(name).png")
            try snapshot(evidence, appearance: appearance, size: nil, to: detail)
            if report.scope == .system && finding.target.supportsSharedLesson {
                let approval = LearningLessonApprovalSheet(
                    store: store,
                    approval: PendingLessonApproval(reviewID: report.id, finding: finding)
                )
                .frame(width: 900, height: 820)
                .foregroundStyle(Theme.text)
                .controlKit()
                .environment(\.colorScheme, scheme)
                let approvalPath = url.deletingPathExtension().appendingPathExtension("approval.\(name).png")
                try snapshot(approval, appearance: appearance, size: nil, to: approvalPath)
            }
        }
    }
}
