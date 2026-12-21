import { describe, expect, it } from "vitest";
import { chooseEngine, reducerModeFor } from "./engineChoice";

describe("chooseEngine", () => {
  const base = { platform: "linux", isKick: true, nativeAvailable: true, setting: "native" } as const;

  it("chooses mpv only on linux kick with native available and setting native", () => {
    expect(chooseEngine(base)).toBe("mpv");
    expect(chooseEngine({ ...base, platform: "windows" })).toBe("hls");
    expect(chooseEngine({ ...base, isKick: false })).toBe("hls");
    expect(chooseEngine({ ...base, nativeAvailable: false })).toBe("hls");
    expect(chooseEngine({ ...base, setting: "webkit" })).toBe("hls");
  });
});

describe("reducerModeFor", () => {
  it("reducerModeFor maps engines to modes", () => {
    expect(reducerModeFor("mpv", "linux")).toBe("continuous");
    expect(reducerModeFor("hls", "linux")).toBe("seekOnly");
    expect(reducerModeFor("hls", "macos")).toBe("seekOnly");
    expect(reducerModeFor("hls", "windows")).toBe("continuous");
    expect(reducerModeFor("hls", "other")).toBe("continuous");
  });
});
