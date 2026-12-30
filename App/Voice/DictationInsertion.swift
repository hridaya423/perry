import AppKit
import ApplicationServices
import AVFoundation
import Speech
import PerryCore
import PerryGuide
import PerryOverlay

extension VoiceController {
    func handleTranscript(_ text: String) {
        hooks.setTranscriptPreview("")
        overlayState.voiceState = .processing
        realtimeVoiceSession?.cancelCurrentResponse()
        let voiceTaskScope = dictationScopedTaskID
        dictationScopedTaskID = nil
        if let voiceTaskScope, voiceTaskScope != hooks.executingTaskID() {
            cancelInput()
            hooks.setStatus("The task changed while you were speaking. Hold the shortcut again.")
            return
        }
        let frontmostApplication = dictationTargetApplication
        let focus = dictationFocus
        let clipboard = dictationClipboardVersion
        dictationFocus = nil
        dictationClipboardVersion = nil
        dictationTargetApplication = nil
        let insertsWithoutPrefix = dictationInsertsWithoutPrefix
        dictationInsertsWithoutPrefix = false
        let frontmostBundleID = frontmostApplication?.bundleIdentifier
        let normalized: String
        do {
            normalized = VoiceTextPolicy.normalize(
                text,
                frontmostBundleID: frontmostBundleID,
                dictionary: try voiceDictionaryEntries()
            )
        } catch {
            hooks.setStatus("I couldn’t read your word replacements.")
            deliverVoiceReply("I couldn’t read your word replacements, so I didn’t send that.")
            return
        }
        let request: String
        if let command = wakeWordGate.match(inTranscript: normalized) {
            deliverVoiceReply("Wake word heard.")
            request = command
        } else {
            request = normalized
        }
        if voiceTaskScope == nil, let insertion = VoiceTextPolicy.insertionText(
            from: request,
            frontmostBundleID: frontmostBundleID,
            dictionary: [:],
            requiresPrefix: !insertsWithoutPrefix
        ) {
            guard let frontmostApplication else {
                keepUnsentDictation(insertion, language: lastDictationLanguageIdentifier, clipboard: clipboard)
                return
            }
            insertTextIntoFrontmostApp(insertion, target: frontmostApplication, focus: focus, clipboard: clipboard)
            return
        }
        if !request.isEmpty { warmSpeechForExpectedReply() }
        hooks.dispatch(request.isEmpty ? nil : request, voiceTaskScope)
    }

    private func insertTextIntoFrontmostApp(
        _ text: String, target: NSRunningApplication, focus: Task<CursorText.Focus?, Never>?, clipboard: Int?
    ) {
        guard let bundleID = target.bundleIdentifier,
              bundleID != Bundle.main.bundleIdentifier else {
            dictationInsertionID = nil
            dictationWorkerTask?.cancel()
            keepUnsentDictation(text, language: lastDictationLanguageIdentifier, clipboard: clipboard)
            return
        }
        let language = lastDictationLanguageIdentifier
        let targetHint = ScreenTargetHint(bundleID: bundleID, processID: target.processIdentifier)
        let insertionID = UUID()
        let previousTask = dictationWorkerTask
        dictationInsertionID = insertionID
        dictationLearnCheckTask?.cancel()
        hooks.setStatus("Typing…")
        // Inserts into one field run strictly in order and none is dropped. Stop clears the id and cancels the
        // newest task, and each task passes that cancellation to the one before it.
        let task = Task { @MainActor [weak self] in
            guard let self else { return }
            if let previousTask {
                await withTaskCancellationHandler { await previousTask.value } onCancel: { previousTask.cancel() }
            }
            guard self.dictationInsertionID != nil, !Task.isCancelled else {
                if self.dictationInsertionID == nil {
                    self.dictationWorkerTask = nil
                }
                return
            }
            do {
                guard let destination = await focus?.value, destination.pid == target.processIdentifier,
                      !target.isTerminated else { throw ScreenError.targetMismatch }
                try await self.workers.withWorker(
                    scope: .dictation,
                    resources: [.application(bundleID)]
                ) { @MainActor worker in
                    try await worker.insertText(text, target: targetHint, focus: destination)
                }
                self.recordDictationBackup(text, language: language, deferred: true)
                guard self.dictationInsertionID == insertionID else { return }
                self.dictationInsertionID = nil
                self.dictationWorkerTask = nil
                self.deliverVoiceReply("Typed it.")
                self.scheduleDictationLearnChecks(
                    inserted: text, target: targetHint, bundleID: bundleID, insertedAt: Date()
                )
            } catch {
                let stopped = self.dictationInsertionID == nil
                if self.dictationInsertionID == insertionID {
                    self.dictationInsertionID = nil
                    self.dictationWorkerTask = nil
                } else if stopped {
                    self.dictationWorkerTask = nil
                }
                guard !stopped, !Task.isCancelled else { return }
                self.keepUnsentDictation(text, language: language, mayHaveTyped: true, clipboard: clipboard)
            }
        }
        dictationWorkerTask = task
    }

    func keepUnsentDictation(_ text: String, language: String?, mayHaveTyped: Bool = false, clipboard: Int? = nil) {
        let saved = recordDictationBackup(text, language: language)
        if let clipboard, pasteboard.changeCount != clipboard {
            let message = saved ? "I couldn’t confirm the edit. Your dictation is in the backup."
                                : "I couldn’t confirm or save the edit. Your clipboard hasn’t changed."
            hooks.setStatus(message)
            deliverVoiceReply(message)
            return
        }
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
        let message = mayHaveTyped
            ? "I couldn’t confirm the text went in, so I copied it. Paste it if it’s missing."
            : "I couldn’t type that, so I copied it. Paste it where you want it."
        hooks.setStatus(message)
        deliverVoiceReply(message)
    }

    private static let backupQueue = DispatchQueue(label: "perry.dictation-backup", qos: .utility)

    /// A delivered insertion's backup is not needed to decide anything, so it leaves the ordered chain.
    /// A failed insertion records synchronously, before the clipboard is touched.
    @discardableResult
    private func recordDictationBackup(_ text: String, language: String?, deferred: Bool = false) -> Bool {
        guard let support = supportDirectory() else { return false }
        let store = DictationBackupStore(
            directory: support.appendingPathComponent(DictationBackupStore.directoryName, isDirectory: true)
        )
        let at = Date()
        if deferred {
            Self.backupQueue.async { try? store.record(text: text, language: language, at: at) }
            return true
        }
        return Self.backupQueue.sync { (try? store.record(text: text, language: language, at: at)) != nil }
    }

    private func scheduleDictationLearnChecks(
        inserted text: String, target: ScreenTargetHint, bundleID: String, insertedAt: Date
    ) {
        dictationLearnCheckTask?.cancel()
        dictationLearnCheckTask = Task { @MainActor [weak self] in
            for delay in [8.0, 17.0] {
                try? await Task.sleep(for: .seconds(delay))
                guard let self, !Task.isCancelled else { return }
                await self.learnDictationEdits(
                    inserted: text, target: target, bundleID: bundleID, insertedAt: insertedAt
                )
            }
        }
    }

    private nonisolated static let dictationTextRoles: Set<String> = [
        "AXTextArea", "AXTextField", "AXWebArea", "AXScrollArea", "AXStaticText", "AXComboBox",
    ]

    private nonisolated static func focusedText(target: ScreenTargetHint, bundleID: String) async -> String? {
        guard AXIsProcessTrusted(),
              let pid = target.processID ?? NSRunningApplication.runningApplications(withBundleIdentifier: bundleID).first?.processIdentifier,
              let focused = AXQuery.element(AXUIElementCreateApplication(pid), kAXFocusedUIElementAttribute),
              dictationTextRoles.contains(AXQuery.string(focused, kAXRoleAttribute) ?? "") else { return nil }
        return AXQuery.string(focused, kAXValueAttribute)
    }

    private func learnDictationEdits(
        inserted: String, target: ScreenTargetHint, bundleID: String, insertedAt: Date
    ) async {
        let insertedTokens = DictationWords.tokens(inserted)
        guard !insertedTokens.isEmpty else { return }
        guard let observed = await Self.focusedText(target: target, bundleID: bundleID) else { return }
        let learned = PersonalDictionaryLearner.learn(
            inserted: inserted, observed: observed, insertedAt: insertedAt, observedAt: Date()
        )
        guard !learned.isEmpty else { return }
        for (spoken, replacement) in learned {
            try? VoiceDictionaryStore(supportDirectory: supportDirectory())
                .set(spoken: spoken, replacement: replacement)
        }
    }
}
