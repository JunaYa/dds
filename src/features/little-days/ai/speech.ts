/**
 * Short dictation for the record composer. Only the transcript leaves this
 * module; no audio is stored. Platforms without a recognizer keep the text
 * field and the keyboard's own dictation key.
 */
import { Channel, invoke } from "@tauri-apps/api/core";
import { isIosApp } from "../components/layout/ios-platform";

export type SpeechFailure = "denied" | "no-speech" | "network" | "failed";
export type Dictation = { stop(): void; abort(): void };
export type DictationHandlers = {
  onStart?(): void;
  onFinishing?(): void;
  onTranscript(text: string, final: boolean): void;
  onEnd(failure?: SpeechFailure): void;
};

type RecognitionResult = { isFinal: boolean; 0: { transcript: string } };
type RecognitionEvent = { resultIndex: number; results: ArrayLike<RecognitionResult> };
type Recognition = {
  lang: string;
  continuous: boolean;
  interimResults: boolean;
  onresult: ((event: RecognitionEvent) => void) | null;
  onerror: ((event: { error: string }) => void) | null;
  onend: (() => void) | null;
  start(): void;
  stop(): void;
  abort(): void;
};
type RecognitionConstructor = new () => Recognition;

function recognizer(): RecognitionConstructor | null {
  const scope = globalThis as unknown as {
    SpeechRecognition?: RecognitionConstructor;
    webkitSpeechRecognition?: RecognitionConstructor;
  };
  return scope.SpeechRecognition ?? scope.webkitSpeechRecognition ?? null;
}

function nativeDictation(lang: string, handlers: DictationHandlers): Dictation {
  const id = crypto.randomUUID();
  let active = true;
  let stopping = false;
  const ready = new Channel<{ started: boolean }>(({ started }) => {
    if (active && started && !stopping) handlers.onStart?.();
  });
  const command = (name: string) => `plugin:native-navigation|${name}`;
  void invoke<{ text?: string; failure?: SpeechFailure }>(command("startDictation"), { id, lang, ready })
    .then(({ text, failure }) => {
      if (!active) return;
      active = false;
      if (text) handlers.onTranscript(text, true);
      handlers.onEnd(text ? undefined : failure ?? "no-speech");
    }, () => {
      if (!active) return;
      active = false;
      handlers.onEnd("failed");
    });
  return {
    stop() {
      if (!active || stopping) return;
      stopping = true;
      handlers.onFinishing?.();
      void invoke(command("stopDictation"), { id }).catch(() => {
        if (!active) return;
        active = false;
        handlers.onEnd("failed");
        void invoke(command("cancelDictation"), { id }).catch(() => {});
      });
    },
    abort() {
      if (!active) return;
      active = false;
      void invoke(command("cancelDictation"), { id }).catch(() => {});
    },
  };
}

function failureOf(error: string): SpeechFailure {
  if (error === "not-allowed" || error === "service-not-allowed") return "denied";
  if (error === "no-speech") return "no-speech";
  if (error === "network") return "network";
  return "failed";
}

export function startDictation(lang: string, handlers: DictationHandlers): Dictation | null {
  if (isIosApp()) return nativeDictation(lang, handlers);
  const Constructor = recognizer();
  if (!Constructor) return null;
  const recognition = new Constructor();
  let finished = false;
  let finalText = "";
  let transcript = "";
  let stopTimeout: ReturnType<typeof setTimeout> | undefined;
  function finish(failure?: SpeechFailure) {
    if (finished) return;
    finished = true;
    clearTimeout(stopTimeout);
    recognition.onresult = null;
    recognition.onerror = null;
    recognition.onend = null;
    handlers.onEnd(failure ?? (transcript ? undefined : "no-speech"));
  }
  recognition.lang = lang;
  recognition.continuous = false;
  recognition.interimResults = true;
  recognition.onresult = (event) => {
    let interim = "";
    for (let i = event.resultIndex; i < event.results.length; i++) {
      const result = event.results[i];
      if (result.isFinal) finalText += result[0].transcript;
      else interim += result[0].transcript;
    }
    transcript = (finalText + interim).trim();
    if (transcript) handlers.onTranscript(transcript, !interim);
  };
  recognition.onerror = (event) => finish(failureOf(event.error));
  recognition.onend = () => finish();
  try {
    recognition.start();
  } catch {
    return null;
  }
  return {
    stop: () => {
      if (finished || stopTimeout !== undefined) return;
      handlers.onFinishing?.();
      stopTimeout = setTimeout(() => {
        finish();
        try { recognition.abort(); } catch { /* Already stopped. */ }
      }, 2500);
      try { recognition.stop(); } catch { finish("failed"); }
    },
    abort: () => {
      finished = true;
      clearTimeout(stopTimeout);
      recognition.onresult = null;
      try { recognition.abort(); } catch { /* Already stopped. */ }
    },
  };
}
