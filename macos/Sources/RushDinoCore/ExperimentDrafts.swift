import Foundation

/// A new Experiment while it is being filled in: a name and the models its Trials
/// compare. Every Trial runs the current harness; only the model differs.
public struct ExperimentDraft: Equatable, Sendable {
    public var name: String
    public var description: String
    public private(set) var models: [ExperimentModel] = []

    public init(name: String = "", description: String = "", models: [ExperimentModel] = []) {
        self.name = name
        self.description = description
        models.forEach { add($0) }
    }

    /// Adds `model` once; a second pick of the same model is ignored, as the server would.
    public mutating func add(_ model: ExperimentModel) {
        if !models.contains(model) { models.append(model) }
    }

    public mutating func remove(_ model: ExperimentModel) {
        models.removeAll { $0 == model }
    }

    /// The first rule the draft breaks, mirroring the server's checks.
    public var validationError: String? {
        if name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return "Name the Experiment." }
        if models.isEmpty { return "Pick at least one model." }
        return nil
    }

    /// `{"name", "description", "models"}` for `POST /api/experiments`.
    public var body: JSONValue {
        .object([
            "name": .string(name.trimmingCharacters(in: .whitespacesAndNewlines)),
            "description": .string(description.trimmingCharacters(in: .whitespacesAndNewlines)),
            "models": .array(models.map(\.body)),
        ])
    }
}
