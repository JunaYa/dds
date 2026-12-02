/**
 * Short dictation for the record composer. Only the transcript leaves this
 * module; no audio is stored. Platforms without a recognizer keep the text
 * field and the keyboard's own dictation key.
 */
export type SpeechFailure = "denied" | "no-speech" | "network" | "failed";
export type Dictation = { stop(): void; abort(): void };
export type DictationHandlers = {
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

export const speechSupported = () => recognizer() !== null;

function failureOf(error: string): SpeechFailure {
  if (error === "not-allowed" || error === "service-not-allowed") return "denied";
  if (error === "no-speech") return "no-speech";
  if (error === "network") return "network";
  return "failed";
}

export function startDictation(lang: string, handlers: DictationHandlers): Dictation | null {
  const Constructor = recognizer();
  if (!Constructor) return null;
  const recognition = new Constructor();
  let failure: SpeechFailure | undefined;
  let finished = false;
  let finalText = "";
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
    handlers.onTranscript((finalText + interim).trim(), !interim);
  };
  recognition.onerror = (event) => {
    if (event.error !== "aborted") failure = failureOf(event.error);
  };
  recognition.onend = () => {
    if (finished) return;
    finished = true;
    handlers.onEnd(failure);
  };
  try {
    recognition.start();
  } catch {
    return null;
  }
  return {
    stop: () => recognition.stop(),
    abort: () => {
      finished = true;
      recognition.onresult = null;
      recognition.abort();
    },
  };
}
