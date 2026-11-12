import Foundation
import RushDinoCore

/// One of the files that make Dino who it is.
struct DinoFile: Identifiable {
    enum Kind: String, CaseIterable, Identifiable {
        case soul, identity, instructions, user

        var id: String { rawValue }
        var filename: String {
            switch self {
            case .soul: "SOUL.md"
            case .identity: "IDENTITY.md"
            case .instructions: "AGENTS.md"
            case .user: "USER.md"
            }
        }
        var title: String {
            switch self {
            case .soul: "Soul"
            case .identity: "Identity"
            case .instructions: "Instructions"
            case .user: "About you"
            }
        }
        var role: String {
            switch self {
            case .soul: "\(Mascot.name)’s character and manner"
            case .identity: "Who \(Mascot.name) is"
            case .instructions: "\(Mascot.name)’s main prompt"
            case .user: "What \(Mascot.name) knows about how you work"
            }
        }
    }

    let kind: Kind
    let file: BrainMemoryFile
    var id: Kind { kind }

    /// The first line of prose, for the panel row.
    var summary: String {
        let line = file.content.split(separator: "\n").lazy
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .first { !$0.isEmpty && !$0.hasPrefix("#") }
        return line.map { $0.trimmingCharacters(in: CharacterSet(charactersIn: "-*_• ")) } ?? "Not written yet."
    }
}

extension AppStore {
    /// Reloads what the Dino settings panel shows: the identity files, the tools and the skills.
    func loadDinoPanel() async {
        guard let api else { return }
        async let memory = try? api.getBrainMemory()
        async let tools = try? api.getRegisteredTools()
        if let state = await memory {
            let files = [state.soul].compactMap { $0 } + (state.identityFiles ?? [])
            dinoFiles = DinoFile.Kind.allCases.compactMap { kind in
                files.first { $0.name == kind.filename }.map { DinoFile(kind: kind, file: $0) }
            }
        }
        if let tools = await tools?.tools, !tools.isEmpty { registeredTools = tools }
        await loadSkills()
    }

    func loadSkills() async {
        guard let api else { return }
        do {
            skills = try await api.getSkillRecords()
            skillsError = nil
        } catch {
            skillsError = "Skills could not be loaded. Check the connection and retry."
        }
        skillsLoaded = true
    }

    /// Saves one of Dino's files; the running chat picks the change up at its next boundary.
    func saveDinoFile(_ kind: DinoFile.Kind, content: String) async -> Bool {
        guard let api, let current = dinoFiles.first(where: { $0.kind == kind }) else { return false }
        do {
            _ = try await api.saveBrainMemory(current.file, content: content)
        } catch {
            self.error = "\(kind.filename) could not be saved. \(error.localizedDescription)"
            return false
        }
        await loadDinoPanel()
        await reloadMetrics()
        await reloadConversationEpoch()
        return true
    }

    /// Sends Dino a message from another page; the floating chat shows the reply.
    func askDino(_ text: String) {
        revealMainChat()
        sendMessage(text)
    }

    /// Opens an Experiment, for example the one a skill's eval suite ran in.
    func openExperiment(_ id: String) {
        selection = .workspace(.experiments)
        guard let api else { return }
        Task { await experiments.select(id, api: api) }
    }

    func saveSkill(_ skill: SkillRecord) async -> Bool {
        guard let api else { return false }
        do {
            try await api.saveSkill(
                name: skill.name, description: skill.description, instructions: skill.instructions, tools: skill.tools
            )
        } catch {
            self.error = "\(skill.name) could not be saved. \(error.localizedDescription)"
            return false
        }
        await loadSkills()
        await reloadMetrics()
        return true
    }

    func deleteSkill(_ name: String) async -> Bool {
        guard let api else { return false }
        do {
            try await api.deleteSkill(name: name)
        } catch {
            self.error = "\(name) could not be deleted. \(error.localizedDescription)"
            return false
        }
        await loadSkills()
        await reloadMetrics()
        return true
    }
}
