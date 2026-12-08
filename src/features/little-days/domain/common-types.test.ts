import { expect, it } from "vitest";
import { commonTypes, lastRecordTimes } from "./common-types";
import { defaultTypes, type CareRecord } from "./model";

const record = (type: string, time: string): CareRecord =>
  ({ id: `${type}-${time}`, child: "baby", type, time, values: {}, note: "" });
const ids = (types: { id: string }[]) => types.map(type => type.id);

it("falls back to the configured order without recent records", () => {
  expect(ids(commonTypes(defaultTypes(), [], "2026-08-14"))).toEqual(["feed", "diaper", "sleep", "bath"]);
});

it("promotes types used in the last 14 days and keeps configured order", () => {
  const records = [
    record("growth", "2026-08-14T08:00"), record("growth", "2026-08-01T08:00"),
    record("vaccine", "2026-08-10T08:00"),
    record("bath", "2026-07-31T08:00"), record("bath", "2026-07-30T08:00"), // outside the window
  ];
  expect(ids(commonTypes(defaultTypes(), records, "2026-08-14"))).toEqual(["feed", "diaper", "vaccine", "growth"]);
});

it("ignores records after the current day", () => {
  expect(ids(commonTypes(defaultTypes(), [record("growth", "2026-08-15T08:00")], "2026-08-14", 1))).toEqual(["feed"]);
});

it("keeps the latest time for each type", () => {
  const latest = lastRecordTimes([record("feed", "2026-08-13T22:10"), record("feed", "2026-08-14T08:30"), record("sleep", "2026-08-01T20:00")]);
  expect(latest.get("feed")).toBe("2026-08-14T08:30");
  expect(latest.get("sleep")).toBe("2026-08-01T20:00");
});
