import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { Button } from "@vita/ui/button";
import { Textarea } from "@vita/ui/textarea";
import { isIosApp } from "../components/layout/ios-platform";
import { Icon } from "../components/common/Icon";
import { RecordForm } from "../components/records/RecordForm";
import { RecordTypeIcon } from "../components/records/RecordTypeIcon";
import { useApp } from "../hooks/useApp";
import { typeName } from "../i18n/record-labels";
import { useI18n } from "../i18n/useI18n";
import type { Locale } from "../i18n/translate";
import { buildDraft, WEIGHT_UNITS, type Answers, type DraftOutcome, type Hint, type WeightUnit } from "./draft";
import type { RecordIntent } from "./intent";
import { interpretText } from "./parse";
import { startDictation, type Dictation, type SpeechFailure } from "./speech";

type Pending = {
  intent: RecordIntent;
  now: Date;
  requestId: string;
  input: "text" | "voice";
  child: string;
  outcome: Exclude<DraftOutcome, { status: "unsupported" }>;
};
type Status = Hint & { tone?: "error" };

const SAMPLES: Record<Locale, string[]> = {
  "zh-CN": ["吃了 150", "八点泡了 120，剩下 30", "拉了便便，颜色正常", "打了乙肝疫苗", "体重称重，112 减 106", "9点开始睡，到现在"],
  "zh-TW": ["吃了 150", "八點泡了 120，剩下 30", "拉了便便，顏色正常", "打了乙肝疫苗", "體重稱重，112 減 106", "9點開始睡，到現在"],
  en: ["Drank 150 mL", "Made 120 at 8, 30 left", "Poop, normal color", "Got the hepatitis B vaccine", "Weighed 112 minus 106 lb", "Slept from 9 until now"],
};
const SPEECH_LANG: Record<Locale, string> = { "zh-CN": "zh-CN", "zh-TW": "zh-TW", en: "en-US" };
const UNSUPPORTED: Record<string, string> = {
  unknown: "Couldn’t tell what to record. Add the type and amount, like “Drank 150 mL”.",
  appointment: "Vaccine appointments aren’t supported yet. Record the vaccine once it’s given.",
  "type-changed": "This record type has changed. Create this record manually.",
  "remaining-exceeds": "These numbers don’t add up. Check them and try again.",
  "future-time": "That time hasn’t happened yet. Check the time and try again.",
};
const SPEECH_FAILURE: Record<SpeechFailure, string> = {
  denied: "Microphone or speech recognition access is off. Allow it in system settings, or type instead.",
  "no-speech": "Didn’t catch anything. Try again or type instead.",
  network: "Voice input needs a connection. Try again or type instead.",
  failed: "Voice input stopped. Try again or type instead.",
};
const UNIT_LABEL: Record<WeightUnit, string> = { kg: "kg", 斤: "jin", lb: "lb" };

export function RecordAssistant({ embedded = false, onSaved }: {
  /** Inside a panel that already has a title: drop the visual heading. */
  embedded?: boolean;
  onSaved?: () => void;
} = {}) {
  const a = useApp();
  const { tr, locale } = useI18n();
  const inputId = useId();
  const [text, setText] = useState("");
  const [pending, setPending] = useState<Pending | null>(null);
  const [status, setStatus] = useState<Status | null>(null);
  const [listening, setListening] = useState(false);
  const dictation = useRef<Dictation | null>(null);
  const spoken = useRef(false);
  const child = a.child;

  // A draft belongs to the child it was made for; switching invalidates it.
  useEffect(() => {
    if (pending && pending.child !== child) {
      setPending(null);
      setStatus({ key: "The child changed. Create the draft again." });
    }
  }, [child, pending]);
  useEffect(() => {
    if (!dictation.current) return;
    dictation.current.abort();
    dictation.current = null;
    setListening(false);
    setStatus(null);
  }, [child]);
  useEffect(() => () => dictation.current?.abort(), []);

  function evaluate(base: Omit<Pending, "outcome">, answers?: Answers) {
    const outcome = buildDraft(base.intent, {
      types: a.types,
      now: base.now,
      requestId: base.requestId,
      input: base.input,
      answers,
      activeTimer: a.session?.child === base.child ? a.session.type : null,
    });
    if (outcome.status === "unsupported") {
      setPending(null);
      setStatus({ key: UNSUPPORTED[outcome.reason], tone: "error" });
      return;
    }
    setStatus(null);
    setPending({ ...base, outcome });
  }

  function generate(value: string) {
    const utterance = value.trim();
    if (!utterance || !child) return;
    evaluate({
      intent: interpretText(utterance),
      now: new Date(),
      requestId: crypto.randomUUID(),
      input: spoken.current ? "voice" : "text",
      child,
    });
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    generate(text);
  }

  function toggleVoice() {
    if (dictation.current) {
      dictation.current.stop();
      return;
    }
    const before = text.trim();
    const native = isIosApp();
    const session = startDictation(SPEECH_LANG[locale], {
      onStart: () => setStatus({ key: "Listening… Tap again to finish." }),
      onFinishing: () => setStatus({ key: "Finishing voice input…" }),
      onTranscript: (transcript) => setText(before ? `${before} ${transcript}` : transcript),
      onEnd: (failure) => {
        dictation.current = null;
        setListening(false);
        if (failure) setStatus({ key: SPEECH_FAILURE[failure], tone: "error" });
        else {
          spoken.current = true;
          setStatus({ key: "Transcript ready. Edit it if needed, then create a draft." });
        }
      },
    });
    if (!session) {
      setStatus({ key: "Voice input isn’t available here. Use the keyboard’s dictation key instead." });
      return;
    }
    dictation.current = session;
    setPending(null);
    setListening(true);
    setStatus({ key: native ? "Waiting for microphone access…" : "Listening… Tap again to finish." });
  }

  const outcome = pending?.outcome;
  const draftType = outcome?.status === "draft" ? outcome.type : null;
  return (
    <section className={`record-assistant${embedded ? " embedded" : ""}`} aria-labelledby={`${inputId}-title`}>
      <div className="assistant-head">
        {!embedded && <span className="assistant-badge"><Icon name="spark" size={19} /></span>}
        <div>
          <h2 id={`${inputId}-title`} className={embedded ? "sr-only" : undefined}>{tr("AI entry")}</h2>
          <span>{tr("Recording for {name}.", { name: a.activeChild?.name ?? "" })}</span>
        </div>
      </div>
      <form className="assistant-composer" onSubmit={submit}>
        <label htmlFor={inputId}>{tr("What happened?")}</label>
        <Textarea
          id={inputId}
          rows={2}
          value={text}
          placeholder={tr("e.g. Made 120 at 8, 30 left")}
          onChange={(event) => {
            setText(event.target.value);
            if (!event.target.value) spoken.current = false;
          }}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
              event.preventDefault();
              event.currentTarget.form?.requestSubmit();
            }
          }}
        />
        <div className="assistant-actions">
          <Button type="button" variant="outline" aria-pressed={listening} onClick={toggleVoice}>
            <Icon name="mic" size={19} />
            {tr(listening ? "Finish voice input" : "Voice input")}
          </Button>
          <Button type="submit" disabled={!text.trim() || listening}>
            {tr("Create draft")}
          </Button>
        </div>
      </form>
      <details className="assistant-samples">
        <summary>{tr("Try an example")}</summary>
        <div>
          {SAMPLES[locale].map((sample) => (
            <Button key={sample} type="button" variant="outline" size="sm" onClick={() => {
              spoken.current = false;
              setText(sample);
              generate(sample);
            }}>
              {sample}
            </Button>
          ))}
        </div>
      </details>
      {status && (
        <p className={`assistant-status${status.tone === "error" ? " error" : ""}`} role={status.tone === "error" ? "alert" : "status"}>
          {tr(status.key, status.params)}
        </p>
      )}
      {pending && outcome?.status === "question" && (
        <div className="assistant-draft" role="group" aria-label={tr("Which unit is the scale using?")}>
          <p>{tr("Which unit is the scale using?")}</p>
          <div className="assistant-actions">
            {WEIGHT_UNITS.map((unit) => (
              <Button key={unit} type="button" variant="outline" onClick={() => evaluate(pending, { weightUnit: unit })}>
                {tr(UNIT_LABEL[unit])}
              </Button>
            ))}
            <Button type="button" variant="ghost" onClick={() => setPending(null)}>{tr("Discard draft")}</Button>
          </div>
        </div>
      )}
      {pending && outcome?.status === "draft" && draftType && (
        <div className="assistant-draft">
          <div className="assistant-head">
            <RecordTypeIcon type={draftType} />
            <div>
              <h3>{tr("{type} · Check and save", { type: typeName(draftType, tr) })}</h3>
              <span>{a.children.find((c) => c.id === pending.child)?.name}</span>
            </div>
          </div>
          {outcome.hints.map((hint) => (
            <p className="assistant-hint" key={hint.key}>{tr(hint.key, hint.params)}</p>
          ))}
          <RecordForm
            key={pending.requestId + JSON.stringify(outcome.draft.values)}
            type={draftType}
            child={pending.child}
            inline
            focusContent
            draft={outcome.draft}
            onComplete={() => {
              setPending(null);
              setText("");
              spoken.current = false;
              setStatus({ key: "Saved to {name}’s records.", params: { name: a.children.find((c) => c.id === pending.child)?.name ?? "" } });
              onSaved?.();
            }}
          />
          <Button type="button" variant="ghost" onClick={() => setPending(null)}>{tr("Discard draft")}</Button>
        </div>
      )}
    </section>
  );
}
