import { emptyIntent, type Clock, type Quantity, type RecordIntent } from "./intent";

/**
 * Offline interpreter for short care notes in Chinese or English. It only
 * describes the utterance; `draft.ts` decides dates, arithmetic and fields.
 */

const DIGITS: Record<string, number> = {
  零: 0, 〇: 0, 一: 1, 二: 2, 两: 2, 兩: 2, 三: 3, 四: 4, 五: 5, 六: 6, 七: 7, 八: 8, 九: 9,
};
const UNITS: Record<string, number> = { 十: 10, 百: 100, 千: 1000 };

export function chineseNumber(text: string): number | null {
  let total = 0;
  let current = 0;
  let lastUnit = 1;
  for (const char of text) {
    if (char in DIGITS) current = DIGITS[char];
    else if (char in UNITS) {
      const unit = UNITS[char];
      total += (current || 1) * unit;
      current = 0;
      lastUnit = unit;
    } else return null;
  }
  // 「一百二」 colloquially means 120: a trailing digit right after 百/千.
  const chars = [...text];
  const trailingAfterUnit = chars.length >= 3 && chars.at(-2)! in UNITS && lastUnit >= 100;
  return total + (trailingAfterUnit ? current * (lastUnit / 10) : current);
}

/** Full-width digits and Chinese numerals become ASCII digits. */
export function normalizeNumbers(input: string) {
  return input
    .replace(/[０-９]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0xfee0))
    .replace(/[．。](?=\d)/g, ".")
    .replace(/[零〇一二两兩三四五六七八九十百千]+/g, (run) => {
      const value = chineseNumber(run);
      return value === null ? run : String(value);
    });
}

const UNIT = String.raw`(ml|毫升|cc|oz|盎司|kg|公斤|千克|斤|g|克|lbs?|磅|cm|厘米|公分)`;
const NOT_A_MINUTE = String.raw`(?!\s*(?:ml|毫升|cc|oz|kg|公斤|千克|斤|g\b|克|lb|磅|cm|厘米|分钟|分鐘|min\b))`;
const PERIOD_WORDS = "凌晨|半夜|早上|早晨|今早|上午|中午|下午|傍晚|晚上|今晚|昨晚|夜里|夜裡";
const ZH_CLOCK = new RegExp(
  String.raw`(${PERIOD_WORDS})?\s*(\d{1,2})\s*(?:[点點]|[时時](?!间|間)|[:：](?=\s*\d))\s*(?:(半)|(\d{1,2})(?!\d)${NOT_A_MINUTE}\s*分?)?`,
  "g",
);
const EN_CLOCK = /\b(?:(?:at|from|since|to|until|till)\s+)?(\d{1,2})(?::(\d{2}))?\s*(a\.?m\.?|p\.?m\.?)(?![a-z])|\b(?:at|from|since|to|until|till)\s+(\d{1,2})(?::(\d{2}))?\b(?!\s*(?:ml|oz|kg|lbs?|min|minutes?|hours?)\b)/gi;

function zhPeriod(word: string | undefined, hour: number): Clock["period"] {
  if (!word) return null;
  if (word === "中午") return hour === 11 ? "am" : "pm";
  return /凌晨|半夜|早上|早晨|今早|上午/.test(word) ? "am" : "pm";
}

function findClocks(text: string) {
  const found: { clock: Clock; index: number; length: number }[] = [];
  for (const m of text.matchAll(ZH_CLOCK)) {
    const hour = Number(m[2]);
    const minute = m[3] ? 30 : m[4] ? Number(m[4]) : 0;
    if (hour > 24 || minute > 59) continue;
    found.push({ clock: { hour, minute, period: zhPeriod(m[1], hour) }, index: m.index, length: m[0].length });
  }
  for (const m of text.matchAll(EN_CLOCK)) {
    const hour = Number(m[1] ?? m[4]);
    const minute = Number(m[2] ?? m[5] ?? 0);
    if (hour > 24 || minute > 59) continue;
    const period = m[3] ? (m[3].toLowerCase().startsWith("a") ? "am" : "pm") : null;
    found.push({ clock: { hour, minute, period }, index: m.index, length: m[0].length });
  }
  return found.sort((a, b) => a.index - b.index);
}

function unitOf(raw: string | undefined): string | null {
  if (!raw) return null;
  const unit = raw.toLowerCase();
  if (["ml", "毫升", "cc"].includes(unit)) return "mL";
  if (["oz", "盎司"].includes(unit)) return "oz";
  if (["kg", "公斤", "千克"].includes(unit)) return "kg";
  if (unit === "斤") return "斤";
  if (["g", "克"].includes(unit)) return "g";
  if (["lb", "lbs", "磅"].includes(unit)) return "lb";
  if (["cm", "厘米", "公分"].includes(unit)) return "cm";
  return null;
}

const NUMBER_WITH_UNIT = new RegExp(String.raw`(\d+(?:\.\d+)?)\s*${UNIT}?`, "gi");
function numbers(text: string) {
  return [...text.matchAll(NUMBER_WITH_UNIT)].map((m) => ({
    value: Number(m[1]),
    unit: unitOf(m[2]),
    index: m.index,
  }));
}

function durationMinutes(text: string): number | null {
  let total = 0;
  let found = false;
  const hours = /(\d+(?:\.\d+)?)?\s*个?\s*(半)?\s*(?:小时|小時|钟头|鐘頭|hours?|hrs?|h\b)/gi;
  for (const m of text.matchAll(hours)) {
    if (!m[1] && !m[2]) continue;
    total += (m[1] ? Number(m[1]) * 60 : 0) + (m[2] ? 30 : 0);
    found = true;
  }
  for (const m of text.matchAll(/(\d+)\s*(?:分钟|分鐘|分|minutes?\b|mins?\b)/gi)) {
    total += Number(m[1]);
    found = true;
  }
  return found ? total : null;
}

const has = (pattern: RegExp, text: string) => pattern.test(text);
const VACCINE = /疫苗|打针|打針|接种|接種|vaccin|\bshots?\b/i;
const APPOINTMENT = /约|約|预约|預約|appointment|scheduled|\bbook/i;
const GROWTH = /体重|體重|称重|稱重|称了|稱了|身高|weigh|height|公斤|斤|\bkg\b|磅|\blbs?\b/i;
const FEED_STRONG = /泡|冲奶|沖奶|奶|喂|餵|毫升|\d\s*ml\b|bottle|feed|\bfed\b|nurs|breast|母乳|辅食|輔食|solids|\b(?:made|prepared|mixed)\s+\d/i;
const SLEEP = /睡|觉|覺|sleep|slept|\bnap/i;
const DIAPER = /便|屎|拉了|尿|diaper|nappy|poop|\bpee|\bwet\b|dirty/i;
const FEED_WEAK = /吃|喝|drank|drink|\bate\b|\beat/i;

function kindOf(text: string): RecordIntent["kind"] {
  if (has(VACCINE, text)) return has(APPOINTMENT, text) ? "appointment" : "vaccine";
  if (has(GROWTH, text)) return "growth";
  if (has(FEED_STRONG, text)) return "feed";
  if (has(SLEEP, text)) return "sleep";
  if (has(DIAPER, text)) return "diaper";
  if (has(FEED_WEAK, text)) return "feed";
  return "unknown";
}

function vaccineName(text: string): string | null {
  const zh = text.match(/([\p{Script=Han}A-Za-z0-9]+?)(?:疫苗)/u);
  if (zh) {
    const name = zh[1].replace(/^(?:今天|刚刚|剛剛|刚|剛|已经|已經)?(?:打了|打|接种了|接種了|接种|接種|约了|約了|预约了|預約了)/, "");
    return name ? `${name}疫苗` : null;
  }
  const en = text.match(/^(?:(?:got|had|gave|received)\s+)?(?:(?:the|a|an)\s+)?(.*?)\s*vaccin/i);
  return en?.[1] ? `${en[1]} vaccine` : null;
}

export function interpretText(input: string): RecordIntent {
  const original = input.trim();
  const text = normalizeNumbers(original);
  const kind = kindOf(text);
  const intent = emptyIntent(kind);
  if (kind === "unknown") return intent;

  const clocks = findClocks(text);
  intent.clock = clocks[0]?.clock ?? null;
  intent.endClock = clocks[1]?.clock ?? null;
  intent.untilNow = /到现在|到現在|到刚才|到剛才|到目前|until now|till now|to now/i.test(text);

  // Quantities are read from the text with clock phrases removed.
  let rest = text;
  for (const { index, length } of [...clocks].reverse())
    rest = rest.slice(0, index) + " ".repeat(length) + rest.slice(index + length);
  const quantities: Quantity[] = [];
  const duration = durationMinutes(rest);
  const withoutDuration = rest
    .replace(/(\d+(?:\.\d+)?)?\s*个?\s*半?\s*(?:小时|小時|钟头|鐘頭|hours?|hrs?|h\b)/gi, " ")
    .replace(/\d+\s*(?:分钟|分鐘|分|minutes?\b|mins?\b)/gi, " ")
    .replace(/\d+\s*(?:号|號|日|月|次|天|周|週|个月|個月)/g, " ");
  const values = numbers(withoutDuration);

  if (kind === "feed") {
    const english = withoutDuration.match(/(\d+(?:\.\d+)?)\s*(ml|oz)?\s*(?:left|remain)/i);
    const leftAt = withoutDuration.search(/剩|left|remain/i);
    if (english) {
      const after = values.find((n) => n.index === english.index);
      const before = values.find((n) => n !== after);
      if (before) quantities.push({ role: "prepared", value: before.value, unit: before.unit });
      quantities.push({ role: "remaining", value: Number(english[1]), unit: unitOf(english[2]) ?? before?.unit ?? null });
    } else if (leftAt >= 0) {
      const before = values.filter((n) => n.index < leftAt).at(-1);
      const after = values.find((n) => n.index > leftAt);
      if (before) quantities.push({ role: "prepared", value: before.value, unit: before.unit });
      if (after) quantities.push({ role: "remaining", value: after.value, unit: after.unit ?? before?.unit ?? null });
    } else if (values[0]) quantities.push({ role: "amount", value: values[0].value, unit: values[0].unit });
    intent.feedMethod = /母乳|亲喂|親餵|nurs|breast/i.test(text)
      ? "Nursing"
      : /辅食|輔食|米粉|solids|puree/i.test(text)
        ? "Solids"
        : null;
  }
  if (kind === "growth") {
    const diff = withoutDuration.match(
      new RegExp(String.raw`(\d+(?:\.\d+)?)\s*${UNIT}?\s*(?:减去|減去|减|減|-|−|minus)\s*(\d+(?:\.\d+)?)\s*${UNIT}?`, "i"),
    );
    const explicit = values.find((n) => n.unit)?.unit ?? null;
    if (diff) {
      const unit = unitOf(diff[2]) ?? unitOf(diff[4]) ?? explicit;
      quantities.push({ role: "before", value: Number(diff[1]), unit }, { role: "after", value: Number(diff[3]), unit });
    } else if (values[0]) quantities.push({ role: "amount", value: values[0].value, unit: values[0].unit });
    if (/身高|height/i.test(text) || values[0]?.unit === "cm") intent.name = "height";
  }
  if (duration !== null) quantities.push({ role: "duration", value: duration, unit: "min" });
  intent.quantities = quantities;

  if (kind === "diaper") {
    intent.diaper = {
      poop: /便|屎|拉了|poop|dirty|\bbm\b/i.test(text),
      pee: /尿(?!布)|\bpee|\bwet\b/i.test(text),
    };
    intent.note = original;
  }
  if (kind === "sleep")
    intent.sleepKind = /夜|晚上|night/i.test(text) ? "Night sleep" : /小睡|午睡|\bnap/i.test(text) ? "Nap" : null;
  if (kind === "vaccine" || kind === "appointment") intent.name = vaccineName(text);
  return intent;
}
