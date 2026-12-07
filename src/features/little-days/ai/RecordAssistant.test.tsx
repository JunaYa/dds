import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { OverlayProvider } from "@vita/ui/overlay";
import { LocaleProvider } from "../i18n/LocaleProvider";
import { WorkspaceProvider } from "../state/WorkspaceProvider";
import { emptyWorkspace } from "../domain/model";
import { useApp } from "../hooks/useApp";
import { STORAGE_KEY, loadWorkspace } from "../storage/workspace";
import { RecordAssistant } from "./RecordAssistant";

function setup() {
  const workspace = emptyWorkspace();
  workspace.children = [
    { id: "baby", name: "Baby", birthday: "2026-01-01" },
    { id: "other", name: "Other", birthday: "2025-01-01" },
  ];
  workspace.child = "baby";
  localStorage.setItem(STORAGE_KEY, JSON.stringify(workspace));
}
let app: ReturnType<typeof useApp>;
function Probe() {
  app = useApp();
  return null;
}
function mount() {
  return render(
    <OverlayProvider><LocaleProvider><WorkspaceProvider><Probe /><RecordAssistant /></WorkspaceProvider></LocaleProvider></OverlayProvider>,
  );
}
const say = (text: string) => {
  fireEvent.change(screen.getByLabelText("What happened?"), { target: { value: text } });
  fireEvent.click(screen.getByRole("button", { name: "Create draft" }));
};
const records = () => loadWorkspace().data.records;

beforeEach(() => {
  localStorage.clear();
  vi.stubGlobal("matchMedia", vi.fn(() => ({ matches: false, addEventListener() {}, removeEventListener() {} })));
});
afterEach(() => vi.unstubAllGlobals());

it("drafts from text and saves only after confirmation", () => {
  setup(); mount();
  say("Drank 150 mL");
  expect(screen.getByRole("heading", { name: "Feeding · Check and save" })).toBeInTheDocument();
  expect(screen.getByLabelText(/Amount/)).toHaveValue(150);
  expect(records()).toHaveLength(0);
  fireEvent.click(screen.getByRole("button", { name: "Save record" }));
  expect(records()).toHaveLength(1);
  expect(records()[0]).toMatchObject({
    child: "baby", type: "feed", values: { method: "Bottle", amount: 150 },
    source: { format: "assistant", data: { input: "text" } },
  });
  expect(JSON.stringify(records()[0])).not.toContain("Drank");
  expect(screen.getByRole("status")).toHaveTextContent("Saved to Baby’s records.");
  expect(screen.getByLabelText("What happened?")).toHaveValue("");
});

it("asks for the weight unit before drafting", () => {
  setup(); mount();
  say("Weighed 112 minus 106");
  expect(screen.queryByRole("button", { name: "Save record" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "kg" }));
  fireEvent.click(screen.getByRole("button", { name: "Save record" }));
  expect(records()[0]).toMatchObject({ type: "growth", values: { weight: 6 } });
});

it("keeps the input when it cannot draft, and blocks impossible numbers", () => {
  setup(); mount();
  say("What a lovely day");
  expect(screen.getByRole("alert")).toHaveTextContent("Couldn’t tell what to record.");
  expect(screen.getByLabelText("What happened?")).toHaveValue("What a lovely day");
  say("Made 120 at 8, 130 left");
  expect(screen.getByRole("alert")).toHaveTextContent("These numbers don’t add up.");
  expect(screen.queryByRole("button", { name: "Save record" })).not.toBeInTheDocument();
});

it("drops a draft when the child changes", () => {
  setup(); mount();
  say("Poop, normal color");
  expect(screen.getByRole("button", { name: "Save record" })).toBeInTheDocument();
  act(() => { app.setChild("other"); });
  expect(screen.queryByRole("button", { name: "Save record" })).not.toBeInTheDocument();
  expect(screen.getByRole("status")).toHaveTextContent("The child changed. Create the draft again.");
});

it("saves the same assistant request only once", () => {
  setup(); mount();
  const record = {
    child: "baby", type: "feed", time: "2026-12-02T11:20", note: "",
    values: { method: "Bottle", amount: 150 },
    source: { format: "assistant", data: { requestId: "same", input: "text" } },
  };
  act(() => { expect(app.saveRecord(record, false)).toBe(true); });
  act(() => { expect(app.saveRecord(record, false)).toBe(true); });
  expect(records()).toHaveLength(1);
});

it("falls back to keyboard dictation when speech is unavailable", () => {
  setup(); mount();
  fireEvent.click(screen.getByRole("button", { name: "Voice input" }));
  expect(screen.getByRole("status")).toHaveTextContent("Use the keyboard’s dictation key instead.");
});

it("puts an editable transcript in the field and marks voice input", () => {
  type Handler = ((event: unknown) => void) | null;
  const instances: { onresult: Handler; onerror: Handler; onend: (() => void) | null }[] = [];
  class FakeRecognition {
    lang = ""; continuous = true; interimResults = false;
    onresult: Handler = null; onerror: Handler = null; onend: (() => void) | null = null;
    constructor() { instances.push(this); }
    start() {}
    stop() { this.onend?.(); }
    abort() {}
  }
  vi.stubGlobal("webkitSpeechRecognition", FakeRecognition);
  setup(); mount();
  fireEvent.click(screen.getByRole("button", { name: "Voice input" }));
  expect(screen.getByRole("button", { name: "Finish voice input" })).toHaveAttribute("aria-pressed", "true");
  act(() => instances[0].onresult?.({ resultIndex: 0, results: [{ isFinal: true, 0: { transcript: "Drank 120 mL" } }] }));
  fireEvent.click(screen.getByRole("button", { name: "Finish voice input" }));
  expect(screen.getByLabelText("What happened?")).toHaveValue("Drank 120 mL");
  expect(screen.getByRole("status")).toHaveTextContent("Transcript ready.");
  fireEvent.click(screen.getByRole("button", { name: "Create draft" }));
  fireEvent.click(screen.getByRole("button", { name: "Save record" }));
  expect(records()[0]).toMatchObject({ values: { amount: 120 }, source: { data: { input: "voice" } } });
});

it("reports a denied microphone", () => {
  const instances: { onerror: ((e: { error: string }) => void) | null; onend: (() => void) | null }[] = [];
  vi.stubGlobal("webkitSpeechRecognition", class {
    onerror: ((e: { error: string }) => void) | null = null; onend: (() => void) | null = null; onresult = null;
    constructor() { instances.push(this); }
    start() {} stop() {} abort() {}
  });
  setup(); mount();
  fireEvent.click(screen.getByRole("button", { name: "Voice input" }));
  act(() => { instances[0].onerror?.({ error: "not-allowed" }); instances[0].onend?.(); });
  expect(screen.getByRole("alert")).toHaveTextContent("Microphone or speech recognition access is off.");
  expect(screen.getByRole("button", { name: "Voice input" })).toHaveAttribute("aria-pressed", "false");
});

it("leaves recording when a recognizer rejects access without sending an end event", () => {
  let fail: ((event: { error: string }) => void) | null = null;
  vi.stubGlobal("webkitSpeechRecognition", class {
    onerror: typeof fail = null;
    start() { fail = this.onerror; }
    stop() {}
    abort() {}
  });
  setup(); mount();
  fireEvent.click(screen.getByRole("button", { name: "Voice input" }));
  act(() => fail?.({ error: "not-allowed" }));
  expect(screen.getByRole("alert")).toHaveTextContent("Microphone or speech recognition access is off.");
  expect(screen.getByRole("button", { name: "Voice input" })).toBeEnabled();
});

it("finishes a silent recognizer after the stop callback times out", () => {
  vi.useFakeTimers();
  try {
    vi.stubGlobal("webkitSpeechRecognition", class {
      start() {}
      stop() {}
      abort() {}
    });
    setup(); mount();
    fireEvent.click(screen.getByRole("button", { name: "Voice input" }));
    fireEvent.click(screen.getByRole("button", { name: "Finish voice input" }));
    act(() => vi.advanceTimersByTime(3000));
    expect(screen.getByRole("alert")).toHaveTextContent("Didn’t catch anything.");
    expect(screen.getByRole("button", { name: "Voice input" })).toBeEnabled();
  } finally {
    vi.useRealTimers();
  }
});

it("uses iOS dictation and shows the final text after stopping", async () => {
  const agent = vi.spyOn(navigator, "userAgent", "get").mockReturnValue("iPhone");
  let resolveTranscript!: (value: { text: string }) => void;
  const transcript = new Promise<{ text: string }>((resolve) => { resolveTranscript = resolve; });
  const invoke = vi.fn((command: string) => command.endsWith("|startDictation") ? transcript : Promise.resolve());
  vi.stubGlobal("isTauri", true);
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke, transformCallback: () => 1 });
  try {
    setup(); mount();
    fireEvent.click(screen.getByRole("button", { name: "Voice input" }));
    expect(screen.getByRole("status")).toHaveTextContent("Waiting for microphone access");
    const start = invoke.mock.calls.find(([command]) => command.endsWith("|startDictation"));
    expect(start).toBeDefined();
    fireEvent.click(screen.getByRole("button", { name: "Finish voice input" }));
    expect(invoke).toHaveBeenCalledWith("plugin:native-navigation|stopDictation", { id: expect.any(String) }, undefined);
    expect(screen.getByRole("status")).toHaveTextContent("Finishing voice input");
    await act(async () => resolveTranscript({ text: "Drank 120 mL" }));
    expect(screen.getByLabelText("What happened?")).toHaveValue("Drank 120 mL");
    expect(screen.getByRole("button", { name: "Voice input" })).toBeEnabled();
  } finally {
    agent.mockRestore();
  }
});
