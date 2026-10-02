import Foundation
import RushDinoCore
import simd

enum GraphSpatialLayout {
    static func positions(entities: [String], facts: [BrainFact]) -> [String: SIMD3<Float>] {
        guard !entities.isEmpty else { return [:] }
        guard entities.count > 1 else { return [entities[0]: .zero] }
        let count = entities.count
        let index = Dictionary(uniqueKeysWithValues: entities.enumerated().map { ($0.element, $0.offset) })
        let radius = max(8, Float(count).squareRoot() * 3)
        var points = (0..<count).map { i -> SIMD3<Float> in
            let y = 1 - Float(i) / Float(count - 1) * 2
            let r = max(0, 1 - y * y).squareRoot()
            let angle = Float(i) * 2.399963
            return SIMD3<Float>(cos(angle) * r, y, sin(angle) * r) * radius
        }
        if count <= 256 {
            for _ in 0..<48 {
                var forces = Array(repeating: SIMD3<Float>.zero, count: count)
                for i in 0..<count {
                    for j in (i + 1)..<count {
                        let delta = points[i] - points[j]
                        let distance = max(0.5, simd_length(delta))
                        let repulsion = delta / distance * min(2, 24 / (distance * distance))
                        forces[i] += repulsion
                        forces[j] -= repulsion
                    }
                }
                for fact in facts {
                    guard let a = index[fact.subject], let b = index[fact.object], a != b else { continue }
                    let delta = points[b] - points[a]
                    let distance = max(0.5, simd_length(delta))
                    let spring = delta / distance * (distance - 11) * 0.035
                    forces[a] += spring
                    forces[b] -= spring
                }
                for i in 0..<count { points[i] += forces[i] * 0.2 - points[i] * 0.003 }
            }
        }
        let center = points.reduce(SIMD3<Float>.zero, +) / Float(count)
        return Dictionary(uniqueKeysWithValues: entities.enumerated().map { ($0.element, points[$0.offset] - center) })
    }
}
