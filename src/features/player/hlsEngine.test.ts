import { describe, expect, it } from "vitest";
import {
  endToEndLatency,
  linuxGoLiveTarget,
  linuxLiveHeadroom,
  linuxStartupLiveTarget,
  liveHlsOptions,
  observedSegmentDuration,
  pickLevel,
  serverClockOffset,
  shouldHoldLastFrame,
  type Quality,
} from "./hlsEngine";

describe("latency", () => {
  it("corrects for a local clock that is behind the server", () => {
    // Measured on the dev machine: local clock 3.45 s behind time.windows.com and IVS SERVER-TIME.
    const serverNow = Date.parse("2026-10-05T12:00:10.000Z");
    const localNow = serverNow - 3450;
    const offset = serverClockOffset(String(serverNow / 1000), localNow);
    expect(offset).toBe(3450);
    const playing = Date.parse("2026-10-05T12:00:07.500Z");
    expect(endToEndLatency(localNow, offset ?? 0, playing)).toBeCloseTo(2.5);
  });

  it("rejects missing server time and implausible results", () => {
    expect(serverClockOffset(undefined, 0)).toBeNull();
    expect(serverClockOffset("not-a-number", 0)).toBeNull();
    expect(endToEndLatency(1000, 0, 5000)).toBeNull(); // frame from the future
    expect(endToEndLatency(1_000_000, 0, 0)).toBeNull(); // > 2 minutes
  });
});

// Rendition ladder observed on a live Kick stream (2026-10-05), in hls.js level order.
const LADDER: Quality[] = [
  { level: 0, height: 1080, label: "1080p60" },
  { level: 1, height: 720, label: "720p60" },
  { level: 2, height: 480, label: "480p" },
  { level: 3, height: 360, label: "360p" },
  { level: 4, height: 160, label: "160p" },
];

describe("pickLevel", () => {
  it("uses adaptive bitrate for auto", () => {
    expect(pickLevel(LADDER, "auto")).toBe(-1);
  });

  it("picks the exact or next lower rendition", () => {
    expect(pickLevel(LADDER, 1080)).toBe(0);
    expect(pickLevel(LADDER, 720)).toBe(1);
    expect(pickLevel(LADDER, 900)).toBe(1);
  });

  it("falls back to the lowest rendition when the preference is below all of them", () => {
    expect(pickLevel(LADDER, 100)).toBe(4);
  });

  it("caps a 1080p preference to what a 720p-only stream offers", () => {
    expect(pickLevel([{ level: 0, height: 720, label: "720p" }], 1080)).toBe(0);
  });
});

describe("liveHlsOptions", () => {
  it("disables progressive partial appends, starts safely behind inlined prefetch, and widens buffer on Linux", () => {
    const linux = liveHlsOptions(true, "linux");
    expect(linux.progressive).toBe(false);
    expect(linux.liveSyncDuration).toBe(9);
    // Kick IVS declares EXT-X-TARGETDURATION:6 so hls.js clamps liveSyncPosition to edge - 6 s;
    // liveMaxLatencyDuration <= 6 triggers a perpetual seek-flicker loop.
    expect(linux.liveMaxLatencyDuration).toBeUndefined();
    expect(linux.maxBufferLength).toBeGreaterThanOrEqual(20);
    expect(linux.nudgeMaxRetry).toBeGreaterThanOrEqual(10);
  });

  it("uses conservative non-progressive buffering on macOS", () => {
    const macos = liveHlsOptions(true, "macos");
    expect(macos.progressive).toBe(false);
    expect(macos.liveSyncDuration).toBe(9);
    expect(macos.maxBufferLength).toBeGreaterThanOrEqual(20);
  });

  it("keeps progressive low-latency appends unchanged on Windows", () => {
    const winLow = liveHlsOptions(true, "windows");
    expect(winLow.progressive).toBe(true);
    expect(winLow.liveSyncDuration).toBeUndefined();
    expect(winLow.maxBufferLength).toBe(12);
    expect(liveHlsOptions(false, "windows").progressive).toBe(false);
  });
});

describe("observedSegmentDuration and linuxLiveHeadroom", () => {
  it("derives the segment duration from recent playlist fragments", () => {
    expect(observedSegmentDuration([{ duration: 4.167 }, { duration: 4.17 }, { duration: 4.16 }])).toBeCloseTo(4.17);
    expect(observedSegmentDuration([{ duration: 2.001 }, { duration: 2.002 }])).toBeCloseTo(2.002);
    expect(observedSegmentDuration([])).toBeNull();
  });

  it("scales Linux headroom to one observed segment plus 1 s margin (minimum 3.0 s)", () => {
    expect(linuxLiveHeadroom(null)).toBe(3);
    expect(linuxLiveHeadroom(2.002)).toBeCloseTo(3.002);
    expect(linuxLiveHeadroom(4.17)).toBeCloseTo(5.17);
  });
});

describe("linuxStartupLiveTarget", () => {
  it("waits for the first live playlist refresh before trimming", () => {
    // hls.js refreshes the first live playlist only after TARGETDURATION (6 s on IVS): trimming before it starves the buffer.
    expect(linuxStartupLiveTarget(10, 16, 1, "linux")).toBeNull();
    expect(linuxStartupLiveTarget(10, 16, 0, "linux")).toBeNull();
    expect(linuxStartupLiveTarget(10, 16, 2, "linux")).toBeCloseTo(13);
  });

  it("trims initial playback to segment-aware headroom on Linux when far behind buffered end", () => {
    expect(linuxStartupLiveTarget(10, 16, 2, "linux")).toBeCloseTo(13);
    expect(linuxStartupLiveTarget(10.9, 16, 2, "linux")).toBeCloseTo(13);
    // 4.17 s stream: headroom = 5.17 s, trim only when > 7.17 s behind buffered end.
    expect(linuxStartupLiveTarget(10, 18, 2, "linux", 4.17)).toBeCloseTo(12.83);
    expect(linuxStartupLiveTarget(11, 18, 2, "linux", 4.17)).toBeNull();
  });

  it("does not seek when already within headroom + 2 s, missing buffer, or on Windows", () => {
    expect(linuxStartupLiveTarget(11.1, 16, 2, "linux")).toBeNull();
    expect(linuxStartupLiveTarget(10, null, 2, "linux")).toBeNull();
    expect(linuxStartupLiveTarget(10, 16, 2, "windows")).toBeNull();
  });
});

describe("linuxGoLiveTarget", () => {
  it("keeps segment-aware headroom on Linux goLive instead of starving", () => {
    expect(linuxGoLiveTarget(10, 16)).toBeCloseTo(13);
    expect(linuxGoLiveTarget(10, 16, 4.17)).toBeCloseTo(10.83);
    expect(linuxGoLiveTarget(14, 16)).toBe(14);
    expect(linuxGoLiveTarget(undefined, 16)).toBeCloseTo(13);
    expect(linuxGoLiveTarget(12, null)).toBe(12);
    expect(linuxGoLiveTarget(undefined, null)).toBeNull();
  });
});

describe("shouldHoldLastFrame", () => {
  it("skips synchronous video-to-canvas snapshot before pipeline teardown on Linux", () => {
    expect(shouldHoldLastFrame("linux")).toBe(false);
    expect(shouldHoldLastFrame("windows")).toBe(true);
  });
});
