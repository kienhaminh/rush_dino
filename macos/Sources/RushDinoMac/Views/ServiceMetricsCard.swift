import RushDinoCore
import SwiftUI

struct ServiceMetricsCard: View {
    let services: [ServiceMetrics]

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                SectionTitle(text: "Tool API usage", size: .panel)
                Spacer()
                Text(MetricsFormat.cost(services.reduce(0) { $0 + $1.costUsd }))
                    .monospacedDigit()
            }
            Meta(text: "Estimated API costs before credits or discounts. Tracking starts when usage is recorded; external MCP billing is not included.")
            if services.isEmpty {
                Meta(text: "No tool API requests recorded in this period.")
            } else {
                ForEach(services) { service in
                    HStack(spacing: 12) {
                        VStack(alignment: .leading, spacing: 3) {
                            Text(service.service.capitalized)
                                .font(.system(size: Theme.secondary, weight: .medium))
                            Meta(text: "\(operationLabel(service.operation)) · \(service.requests) requests")
                        }
                        Spacer()
                        VStack(alignment: .trailing, spacing: 3) {
                            Text(service.requests == service.unpricedRequests
                                ? "Price unavailable"
                                : MetricsFormat.cost(service.costUsd))
                                .monospacedDigit()
                            if service.unpricedRequests > 0 {
                                Meta(text: "\(service.unpricedRequests) unpriced")
                            }
                        }
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(14)
        .card(fill: Theme.surface)
    }

    private func operationLabel(_ operation: String) -> String {
        switch operation {
        case "web_search": "Web search"
        case "generate_content": "Image generation"
        case "jev.evaluate": "Evaluation"
        default: operation
        }
    }
}
