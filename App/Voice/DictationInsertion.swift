import AppKit
import ApplicationServices
import AVFoundation
import Speech
import PerryCore
import PerryGuide
import PerryOverlay
import PerryRuntimes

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
                dictationSpeechEndedAt = nil
                keepUnsentDictation(insertion, language: lastDictationLanguageIdentifier)
                return
            }
            insertTextIntoFrontmostApp(insertion, target: frontmostApplication)
            return
        }
        dictationSpeechEndedAt = nil
        if !request.isEmpty { warmSpeechForExpectedReply() }
        hooks.dispatch(request.isEmpty ? nil : request, voiceTaskScope)
    }

    private func insertTextIntoFrontmostApp(_ text: String, target: NSRunningApplication) {
        guard let bundleID = target.bundleIdentifier,
              bundleID != Bundle.main.bundleIdentifier else {
            dictationInsertionID = nil
            dictationWorkerTask?.cancel()
            keepUnsentDictation(text, language: lastDictationLanguageIdentifier)
            return
        }
        let speechEndedAt = dictationSpeechEndedAt
        dictationSpeechEndedAt = nil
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
                let insertedAt = try await self.workers.withWorker(
                    scope: .dictation,
                    resources: [.application(bundleID)]
                ) { @MainActor worker in
                    _ = try await worker.insertText(text, target: targetHint)
                    return DispatchTime.now().uptimeNanoseconds
                }
                self.recordInsertionLatency(speechEndedAt: speechEndedAt, insertedAt: insertedAt)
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
                self.keepUnsentDictation(text, language: language, mayHaveTyped: true)
            }
        }
        dictationWorkerTask = task
    }

    private func recordInsertionLatency(speechEndedAt: UInt64?, insertedAt: UInt64) {
        guard let speechEndedAt, let performanceSampleLog else { return }
        let elapsed = insertedAt &- speechEndedAt
        Task { @MainActor [weak self] in
            do {
                try await performanceSampleLog.append(PerformanceSample(
                    metricID: "dictation.speech_end_to_insert",
                    collector: "perry.app.cua-dictation-insert.v1",
                    unit: "ms",
                    value: Double(elapsed) / 1_000_000,
                    scenario: "cua-verified-text-insertion"
                ))
            } catch {
                self?.hooks.setStatus("Performance recording failed: \(error.localizedDescription)")
            }
        }
    }

    func keepUnsentDictation(_ text: String, language: String?, mayHaveTyped: Bool = false) {
        recordDictationBackup(text, language: language)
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
    private func recordDictationBackup(_ text: String, language: String?, deferred: Bool = false) {
        guard let support = supportDirectory() else { return }
        let store = DictationBackupStore(
            directory: support.appendingPathComponent(DictationBackupStore.directoryName, isDirectory: true)
        )
        let at = Date()
        if deferred {
            Self.backupQueue.async { try? store.record(text: text, language: language, at: at) }
        } else {
            try? store.record(text: text, language: language, at: at)
        }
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

    private static let dictationTextRoles: Set<String> = [
        "AXTextArea", "AXTextField", "AXWebArea", "AXScrollArea", "AXStaticText", "AXComboBox",
    ]

    private func focusedTextValue(target: ScreenTargetHint, bundleID: String) -> String? {
        guard AXIsProcessTrusted() else { return nil }
        let pid = target.processID
            ?? NSRunningApplication.runningApplications(withBundleIdentifier: bundleID)
                .first?.processIdentifier
        guard let pid else { return nil }
        let app = AXUIElementCreateApplication(pid)
        var focusedRef: CFTypeRef?
        guard AXUIElementCopyAttributeValue(
            app, kAXFocusedUIElementAttribute as CFString, &focusedRef
        ) == .success, let focused = focusedRef else { return nil }
        let element = focused as! AXUIElement
        var roleRef: CFTypeRef?
        guard AXUIElementCopyAttributeValue(
            element, kAXRoleAttribute as CFString, &roleRef
        ) == .success,
              Self.dictationTextRoles.contains(roleRef as? String ?? "") else { return nil }
        var valueRef: CFTypeRef?
        guard AXUIElementCopyAttributeValue(
            element, kAXValueAttribute as CFString, &valueRef
        ) == .success else { return nil }
        return valueRef as? String
    }

    private func learnDictationEdits(
        inserted: String, target: ScreenTargetHint, bundleID: String, insertedAt: Date
    ) async {
        let insertedTokens = DictationWords.tokens(inserted)
        guard !insertedTokens.isEmpty else { return }
        guard let observed = focusedTextValue(target: target, bundleID: bundleID) else { return }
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
