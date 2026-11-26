import { describe, expect, it } from "vitest";
import { formatBytes, formatEta, formatPercent, formatSpeed } from "./format";

const GiB = 1024 ** 3;

describe("formatters", () => {
  it("uses binary units and the locale's decimal separator", () => {
    expect(formatBytes(6.1 * GiB, "en")).toBe("6.1 GiB");
    expect(formatBytes(6.1 * GiB, "pl")).toBe("6,1 GiB");
    expect(formatBytes(512, "pl")).toBe("512 B");
    expect(formatBytes(754 * 1024 ** 2, "en")).toBe("754 MiB");
    expect(formatSpeed(1536, "pl")).toBe("1,5 KiB/s");
  });

  it("never shows 100% for an incomplete torrent", () => {
    expect(formatPercent(0.999, "en")).toBe("99%");
    expect(formatPercent(1, "en")).toBe("100%");
  });

  it("formats ETA per language", () => {
    expect(formatEta(41, "en")).toBe("41 sec");
    expect(formatEta(180, "pl")).toBe("3 min");
    expect(formatEta(2 * 3600 + 5 * 60, "en")).toBe("2 hr 5 min");
    expect(formatEta(2 * 3600, "pl")).toBe("2 godz.");
  });
});
