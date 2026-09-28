import Foundation

extension AppStore {
    func startDictation() {
        guard let api, booted, !isSending, !chatBusy else { return }
        dictationController.start(api: api, draft: composerText) { [weak self] draft in
            self?.applyDictationDraft(draft)
        }
    }

    func stopDictation() {
        dictationController.stop()
    }

    func cancelDictation() {
        dictationController.cancel()
    }
}
