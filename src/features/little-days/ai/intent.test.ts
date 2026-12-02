import { describe, expect, it } from "vitest";
import { defaultTypes } from "../domain/model";
import { buildDraft, resolveClock, type DraftContext } from "./draft";
import { recordIntentSchema } from "./intent";
import { chineseNumber, interpretText, normalizeNumbers } from "./parse";

// 2026-12-02 11:20 local time, the anchor used by the plan's examples.
const now = new Date(2026, 11, 2, 11, 20);
const context = (patch: Partial<DraftContext> = {}): DraftContext => ({
  types: defaultTypes(), now, requestId: "req-1", input: "text", ...patch,
});
const draftOf = (text: string, patch?: Partial<DraftContext>) => {
  const intent = interpretText(text);
  expect(recordIntentSchema.safeParse(intent).success).toBe(true);
  return buildDraft(intent, context(patch));
};

describe("numbers", () => {
  it("reads Chinese numerals and full-width digits", () => {
    expect(chineseNumber("十二")).toBe(12);
    expect(chineseNumber("一百二")).toBe(120);
    expect(chineseNumber("一百零五")).toBe(105);
    expect(chineseNumber("两")).toBe(2);
    expect(normalizeNumbers("八点泡了一百二，剩下三十")).toBe("8点泡了120，剩下30");
    expect(normalizeNumbers("吃了１５０")).toBe("吃了150");
  });
});

describe("plan examples", () => {
  it("吃了 150 → bottle feed of 150 mL now", () => {
    const result = draftOf("吃了 150");
    expect(result).toMatchObject({
      status: "draft",
      type: { id: "feed" },
      draft: { values: { method: "Bottle", amount: 150 }, time: "2026-12-02T11:20", note: "" },
    });
  });

  it("八点泡了 120，剩下 30 → 90 mL at 08:00 with the calculation shown", () => {
    const result = draftOf("八点泡了 120，剩下 30");
    expect(result).toMatchObject({ status: "draft", draft: { values: { amount: 90 }, time: "2026-12-02T08:00" } });
    if (result.status !== "draft") throw new Error();
    expect(result.hints.map((h) => h.key)).toContain("{prepared} mL prepared − {remaining} mL left.");
    expect(result.hints.map((h) => h.key)).toContain("Read the time as {time}. Check it before saving.");
  });

  it("blocks a remainder larger than what was prepared", () => {
    expect(draftOf("八点泡了 120，剩下 130")).toEqual({ status: "unsupported", reason: "remaining-exceeds" });
  });

  it("拉了便便，颜色正常 → one dirty diaper keeping the user's words", () => {
    expect(draftOf("拉了便便，颜色正常")).toMatchObject({
      status: "draft",
      type: { id: "diaper" },
      draft: { values: { kind: "Dirty" }, note: "拉了便便，颜色正常" },
    });
  });

  it("vaccine appointments are reported as not supported yet", () => {
    expect(draftOf("约了12号上午10点打疫苗")).toEqual({ status: "unsupported", reason: "appointment" });
  });

  it("体重称重，112 减 106 asks for the unit, then converts", () => {
    expect(draftOf("体重称重，112 减 106")).toMatchObject({ status: "question", question: "weight-unit" });
    expect(draftOf("体重称重，112 减 106", { answers: { weightUnit: "kg" } })).toMatchObject({
      status: "draft", draft: { values: { weight: 6 } },
    });
    expect(draftOf("体重称重，112 减 106", { answers: { weightUnit: "斤" } })).toMatchObject({
      status: "draft", draft: { values: { weight: 3 } },
    });
    expect(draftOf("Weighed 112 minus 106 lb")).toMatchObject({ status: "draft", draft: { values: { weight: 2.72 } } });
    expect(draftOf("体重 13.2 lb")).toMatchObject({ status: "draft", draft: { values: { weight: 5.99 } } });
  });

  it("9点开始睡，到现在 at 11:20 → 140 minutes from 09:00", () => {
    expect(draftOf("9点开始睡，到现在")).toMatchObject({
      status: "draft", type: { id: "sleep" }, draft: { values: { duration: 140 }, time: "2026-12-02T09:00" },
    });
  });
});

describe("time resolution", () => {
  it("crosses midnight to the latest past time", () => {
    const early = new Date(2026, 11, 2, 2, 0);
    expect(draftOf("9点睡到现在", { now: early })).toMatchObject({
      draft: { values: { duration: 300 }, time: "2026-12-01T21:00" },
    });
  });

  it("uses explicit parts of the day and ranges", () => {
    expect(resolveClock({ hour: 8, minute: 0, period: "pm" }, now).date.getDate()).toBe(1);
    expect(draftOf("晚上9点睡到早上6点半", { now })).toMatchObject({
      draft: { values: { duration: 570, kind: "Night sleep" }, time: "2026-12-01T21:00" },
    });
    expect(draftOf("11 点 20 喝了 60")).toMatchObject({ draft: { values: { amount: 60 }, time: "2026-12-02T11:20" } });
  });

  it("counts back from now when only a duration is given", () => {
    expect(draftOf("睡了一个半小时")).toMatchObject({ draft: { values: { duration: 90 }, time: "2026-12-02T09:50" } });
  });

  it("does not treat a quantity after the clock as minutes", () => {
    expect(draftOf("8点 120ml")).toMatchObject({ draft: { values: { amount: 120 }, time: "2026-12-02T08:00" } });
  });
});

describe("field mapping", () => {
  it("refuses to fill fields whose unit or options were customised", () => {
    const types = defaultTypes();
    types.find((t) => t.id === "feed")!.fields.find((f) => f.id === "amount")!.unit = "oz";
    expect(draftOf("吃了 150", { types })).toEqual({ status: "unsupported", reason: "type-changed" });
  });

  it("marks the draft with a minimal source and no utterance", () => {
    const result = draftOf("喝了 150", { input: "voice", requestId: "abc" });
    expect(result).toMatchObject({ draft: { source: { format: "assistant", data: { requestId: "abc", input: "voice" } } } });
  });

  it("understands English and nursing, vaccine and unknown input", () => {
    expect(draftOf("Drank 150 mL")).toMatchObject({ draft: { values: { method: "Bottle", amount: 150 } } });
    expect(draftOf("Made 120 at 8, 30 left")).toMatchObject({ draft: { values: { amount: 90 }, time: "2026-12-02T08:00" } });
    expect(draftOf("亲喂 15 分钟")).toMatchObject({ draft: { values: { method: "Nursing", duration: 15 } } });
    expect(draftOf("打了乙肝疫苗")).toMatchObject({ draft: { values: { vaccine: "乙肝疫苗", date: "2026-12-02" } } });
    expect(draftOf("尿了")).toMatchObject({ draft: { values: { kind: "Wet" } } });
    expect(draftOf("今天天气不错")).toEqual({ status: "unsupported", reason: "unknown" });
  });

  it("warns about a running sleep timer", () => {
    const result = draftOf("睡了 30 分钟", { activeTimer: "sleep" });
    if (result.status !== "draft") throw new Error();
    expect(result.hints.map((h) => h.key)).toContain("A sleep timer is running. Finish it from the timer to avoid a duplicate.");
  });
});
