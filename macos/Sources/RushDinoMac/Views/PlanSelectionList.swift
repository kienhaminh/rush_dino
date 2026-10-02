import RushDinoCore
import SwiftUI

struct PlanSelectionList: View {
    let plans: [PlanSummary]
    let selectedPlanID: String?
    let availableSources: [String]
    @Binding var selectedSource: String
    let sourceFor: (PlanSummary) -> String
    let openPlan: (String) -> Void
    let resumePlan: (PlanSummary) -> AnyView

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                SectionTitle(text: "Plans", count: plans.count)
                Spacer()
                MenuPicker("Source", selection: $selectedSource, options: ["all"] + availableSources) {
                    $0 == "all" ? "All sources" : $0.capitalized
                }
                .controlSize(.small)
                .fixedSize()
            }
            if plans.isEmpty {
                Text("No plans match this source.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .padding(.vertical, 12)
            } else {
                LazyVStack(spacing: 4) {
                    ForEach(plans) { planSummary in
                        Button {
                            openPlan(planSummary.planId)
                        } label: {
                            PlanListRow(
                                plan: planSummary,
                                source: sourceFor(planSummary),
                                selected: planSummary.planId == selectedPlanID
                            )
                        }
                        .buttonStyle(.plain)
                        .overlay(alignment: .bottomTrailing) { resumePlan(planSummary).padding(6) }
                    }
                }
            }
        }
    }

}
