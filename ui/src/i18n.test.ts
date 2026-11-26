import { describe, expect, it } from "vitest";
import en from "./locales/en.json";
import pl from "./locales/pl.json";

function keys(obj: object, prefix = ""): string[] {
  return Object.entries(obj).flatMap(([k, v]) =>
    typeof v === "object" && v !== null ? keys(v, `${prefix}${k}/`) : [`${prefix}${k}`],
  );
}

const placeholders = (s: string) => (s.match(/{{\w+}}/g) ?? []).sort();

describe("locales", () => {
  it("pl and en have the same keys", () => {
    expect(keys(pl).sort()).toEqual(keys(en).sort());
  });

  it("translations use the same placeholders", () => {
    const flat = (o: object): Record<string, string> =>
      Object.fromEntries(keys(o).map((k) => [k, k.split("/").reduce((a: any, p) => a[p], o)]));
    const p = flat(pl), e = flat(en);
    for (const k of Object.keys(e)) expect(placeholders(p[k]), k).toEqual(placeholders(e[k]));
  });
});
