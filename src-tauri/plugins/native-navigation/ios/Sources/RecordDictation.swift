import AVFoundation
import Speech
import Tauri

final class RecordDictation {
    struct Options: Decodable {
        let id: String
        let lang: String
        let ready: Channel
    }

    struct SessionOptions: Decodable {
        let id: String
    }

    private final class Session {
        let options: Options
        let invoke: Invoke
        var transcript = ""
        var stopping = false
        var recognizer: SFSpeechRecognizer?
        var request: SFSpeechAudioBufferRecognitionRequest?
        var task: SFSpeechRecognitionTask?
        var engine: AVAudioEngine?
        var previousAudio: (AVAudioSession.Category, AVAudioSession.Mode, AVAudioSession.CategoryOptions)?

        init(_ options: Options, invoke: Invoke) {
            self.options = options
            self.invoke = invoke
        }
    }

    private var session: Session?

    func start(_ options: Options, invoke: Invoke) {
        if let previous = session { complete(previous, failure: "failed") }
        let current = Session(options, invoke: invoke)
        session = current
        let authorizeMicrophone: (Bool) -> Void = { allowed in
            DispatchQueue.main.async {
                guard self.session === current else { return }
                guard allowed else { self.complete(current, failure: "denied"); return }
                SFSpeechRecognizer.requestAuthorization { authorization in
                    DispatchQueue.main.async {
                        guard self.session === current else { return }
                        guard authorization == .authorized else {
                            self.complete(current, failure: "denied")
                            return
                        }
                        self.capture(current)
                    }
                }
            }
        }
        if #available(iOS 17, *) {
            AVAudioApplication.requestRecordPermission(completionHandler: authorizeMicrophone)
        } else {
            AVAudioSession.sharedInstance().requestRecordPermission(authorizeMicrophone)
        }
    }

    private func capture(_ current: Session) {
        guard let recognizer = SFSpeechRecognizer(locale: Locale(identifier: current.options.lang)),
              recognizer.isAvailable else {
            complete(current, failure: "failed")
            return
        }
        let audio = AVAudioSession.sharedInstance()
        let previous = (audio.category, audio.mode, audio.categoryOptions)
        do {
            try audio.setCategory(.playAndRecord, mode: .default, options: [.defaultToSpeaker])
            current.previousAudio = previous
            try audio.setActive(true)
            let engine = AVAudioEngine()
            let input = engine.inputNode
            let format = input.outputFormat(forBus: 0)
            guard format.sampleRate > 0 && format.channelCount > 0 else {
                complete(current, failure: "failed")
                return
            }
            let request = SFSpeechAudioBufferRecognitionRequest()
            request.shouldReportPartialResults = true
            request.requiresOnDeviceRecognition = recognizer.supportsOnDeviceRecognition
            input.installTap(onBus: 0, bufferSize: 1024, format: format) { buffer, _ in
                request.append(buffer)
            }
            current.engine = engine
            current.recognizer = recognizer
            current.request = request
            current.task = recognizer.recognitionTask(with: request) { [weak self, weak current] result, error in
                DispatchQueue.main.async {
                    guard let self = self, let current = current, self.session === current else { return }
                    if let result = result { current.transcript = result.bestTranscription.formattedString }
                    if result?.isFinal == true || error != nil {
                        self.complete(current, failure: error != nil && !current.stopping ? "failed" : nil)
                    }
                }
            }
            engine.prepare()
            try engine.start()
            current.options.ready.send(["started": true] as JsonObject)
            DispatchQueue.main.asyncAfter(deadline: .now() + 30) { [weak self, weak current] in
                if let current = current { self?.stop(current.options.id) }
            }
        } catch {
            complete(current, failure: "failed")
        }
    }

    func stop(_ id: String) {
        guard let current = session, current.options.id == id, !current.stopping else { return }
        guard current.request != nil else { complete(current); return }
        current.stopping = true
        stopCapture(current)
        current.request?.endAudio()
        DispatchQueue.main.asyncAfter(deadline: .now() + 2) { [weak self, weak current] in
            guard let current = current else { return }
            self?.complete(current)
        }
    }

    func cancel(_ id: String) {
        guard let current = session, current.options.id == id else { return }
        complete(current, failure: "failed")
    }

    private func stopCapture(_ current: Session) {
        if let engine = current.engine {
            engine.stop()
            engine.inputNode.removeTap(onBus: 0)
            current.engine = nil
        }
        if let previous = current.previousAudio {
            current.previousAudio = nil
            let audio = AVAudioSession.sharedInstance()
            if previous.0 != .playback && previous.0 != .playAndRecord {
                try? audio.setActive(false, options: .notifyOthersOnDeactivation)
            }
            try? audio.setCategory(previous.0, mode: previous.1, options: previous.2)
        }
    }

    private func complete(_ current: Session, failure: String? = nil) {
        guard session === current else { return }
        session = nil
        stopCapture(current)
        current.task?.cancel()
        let text = current.transcript.trimmingCharacters(in: .whitespacesAndNewlines)
        if text.isEmpty { current.invoke.resolve(["failure": failure ?? "no-speech"]) }
        else { current.invoke.resolve(["text": text]) }
    }
}
