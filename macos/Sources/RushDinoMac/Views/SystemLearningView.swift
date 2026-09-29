import RushDinoCore
import SwiftUI

@MainActor
struct SystemLearningView: View {
    @Bindable var store: AppStore

    @State private var selectedReviewID: String?
    @State private var pendingApproval: PendingLessonApproval?
    @State private var lessonToRevoke: LearningLesson?

    private var state: LearningReviewState {
        store.learningReviewState(for: .system)
    }

    private var selectedReview: LearningReview? {
        state.reviews.first { $0.id == selectedReviewID } ?? state.reviews.first
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 24) {
                pageHeader
                reviewSection
                sharedLessonsSection
            }
            .pagePadding()
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Theme.canvas)
        .task {
            async let reviews: Void = store.loadSystemLearningReviews()
            async let lessons: Void = store.loadLearningLessons()
            _ = await (reviews, lessons)
        }
        .sheet(item: $pendingApproval) { approval in
            LearningLessonApprovalSheet(store: store, approval: approval)
                .hintHost()
                .frame(minWidth: 760, minHeight: 680)
        }
        .confirmationDialog(
            "Revoke this shared lesson?",
            isPresented: Binding(
                get: { lessonToRevoke != nil },
                set: { if !$0 { lessonToRevoke = nil } }
            ),
            titleVisibility: .visible,
            presenting: lessonToRevoke
        ) { lesson in
            Button("Revoke Lesson", role: .destructive) {
                lessonToRevoke = nil
                Task { await store.revokeLearningLesson(id: lesson.id) }
            }
        } message: { _ in
            Text("New turns stop receiving this lesson. Active work keeps the guidance it started with.")
        }
    }

    private var pageHeader: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 12) {
                PageTitle(text: Destination.learning.title)
                Spacer()
                Button {
                    Task {
                        async let reviews: Void = store.loadSystemLearningReviews(forceRefresh: true)
                        async let lessons: Void = store.loadLearningLessons(forceRefresh: true)
                        _ = await (reviews, lessons)
                    }
                } label: {
                    Image(systemName: "arrow.clockwise")
                }
                .buttonStyle(.icon)
                .help("Refresh system learning reviews and shared lessons")
                .accessibilityLabel("Refresh system learning")
                .disabled(store.api == nil || state.isLoading || state.isAnalyzing || store.learningLessonsLoading)

                Button {
                    Task {
                        await store.analyzeSystemLearning()
                        selectedReviewID = nil
                    }
                } label: {
                    if state.isAnalyzing {
                        HStack(spacing: 7) {
                            ProgressView().controlSize(.small)
                            Text("Analyzing…")
                        }
                    } else {
                        Label("Analyze system work", systemImage: "sparkles")
                    }
                }
                .buttonStyle(.primary)
                .controlSize(.small)
                .help("Review recent system chat and failed-tool work with the configured model.")
                .accessibilityIdentifier("system-learning-analyze")
                .disabled(store.api == nil || state.isLoading || state.isAnalyzing)
            }

            Text("Reviews Main and project work, including failed tool episodes. Trace-backed evidence links findings to their source work.")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var reviewSection: some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionTitle(text: "System reviews", count: state.reviews.isEmpty ? nil : state.reviews.count)

            if let error = state.error {
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.danger)
                    .fixedSize(horizontal: false, vertical: true)
                if !state.reviews.isEmpty {
                    Text("Showing the last saved review.")
                        .font(.system(size: Theme.micro))
                        .foregroundStyle(Theme.textMuted)
                }
            }

            if let selectedReview {
                if selectedReview.id != state.reviews.first?.id {
                    HStack {
                        Text("Review from \(selectedReview.formattedCreatedAt)")
                            .font(.system(size: Theme.micro))
                            .foregroundStyle(Theme.textMuted)
                        Spacer()
                        Button("Show latest") { selectedReviewID = nil }
                            .controlSize(.small)
                    }
                }
                ProjectLearningReportView(
                    review: selectedReview,
                    openTrace: { traceID in store.openToolTrace(traceID, spanID: nil) },
                    approveLesson: { finding in
                        pendingApproval = PendingLessonApproval(reviewID: selectedReview.id, finding: finding)
                    }
                )
            } else if state.isLoading {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Loading saved reviews…")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                }
                .padding(.vertical, 8)
            } else if store.api == nil {
                Text("System learning review history appears when the server is connected.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
            } else if state.error == nil && state.hasLoaded {
                Text("No system learning reviews yet. Analyze recent work to inspect coverage and evidence.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if state.reviews.count > 1 {
                ProjectLearningHistory(
                    reviews: Array(state.reviews.dropFirst()),
                    selectedReviewID: $selectedReviewID
                )
            }
        }
    }

    private var sharedLessonsSection: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                SectionTitle(text: "Shared lessons", count: store.activeLearningLessons.count)
                Spacer()
                Button {
                    Task { await store.loadLearningLessons(forceRefresh: true) }
                } label: {
                    Image(systemName: "arrow.clockwise")
                }
                .buttonStyle(.icon)
                .help("Refresh active shared lessons")
                .accessibilityLabel("Refresh shared lessons")
                .disabled(store.api == nil || store.learningLessonsLoading || store.learningLessonPendingID != nil)
            }

            Text("Main-instruction lessons affect Main only. Skill, knowledge, and tool-usage lessons reach Main and the team. New turns receive changes; active work keeps current guidance. Lessons do not rewrite skill files, the knowledge graph, or tool implementations.")
                .font(.system(size: Theme.micro))
                .foregroundStyle(Theme.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            Text("Up to 12 active lessons and 6,000 combined instruction characters are shared.")
                .font(.system(size: Theme.micro, weight: .medium))
                .foregroundStyle(Theme.textMuted)

            if let error = store.learningLessonsError {
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.danger)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if store.learningLessonsLoading {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Loading shared lessons…")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                }
                .padding(.vertical, 8)
            } else if store.activeLearningLessons.isEmpty, store.learningLessonsLoaded {
                Text("No active shared lessons. Review an eligible system finding to approve a lesson.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            } else if !store.activeLearningLessons.isEmpty {
                VStack(spacing: 8) {
                    ForEach(store.activeLearningLessons) { lesson in
                        SharedLearningLessonCard(
                            lesson: lesson,
                            isPending: store.learningLessonPendingID == lesson.id,
                            revoke: { lessonToRevoke = lesson }
                        )
                    }
                }
            }
        }
        .padding(.top, 6)
    }
}

private struct SharedLearningLessonCard: View {
    let lesson: LearningLesson
    let isPending: Bool
    let revoke: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top, spacing: 8) {
                VStack(alignment: .leading, spacing: 5) {
                    Text(lesson.targetTitle)
                        .font(.system(size: Theme.secondary, weight: .semibold))
                        .foregroundStyle(Theme.accentText)
                    Meta(text: "Approved \(lesson.formattedCreatedAt)")
                }
                Spacer(minLength: 8)
                Button(action: revoke) {
                    if isPending {
                        ProgressView().controlSize(.small)
                    } else {
                        Label("Revoke", systemImage: "minus.circle")
                    }
                }
                .buttonStyle(.secondary)
                .controlSize(.small)
                .disabled(isPending)
            }
            Text(lesson.instruction)
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.text)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(fill: Theme.surface)
    }
}

private extension LearningLesson {
    var targetTitle: String {
        guard let targetName, !targetName.isEmpty else { return target.displayTitle }
        return "\(target.displayTitle) — \(targetName)"
    }

    var formattedCreatedAt: String {
        let formatter = ISO8601DateFormatter()
        let parsed = formatter.date(from: createdAt)
            ?? {
                formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
                return formatter.date(from: createdAt)
            }()
        return parsed?.formatted(date: .abbreviated, time: .shortened) ?? createdAt
    }
}
