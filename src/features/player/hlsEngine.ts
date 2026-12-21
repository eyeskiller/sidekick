import Hls, { ErrorTypes, Events, type ErrorData, type HlsConfig, type Level } from "hls.js";
import { platform, type Platform } from "@/lib/platform";
import { bufferAhead, linuxLiveHeadroom } from "./latencyReducer";
import { EncoderAwareFragmentLoader } from "./fragmentLoader";
import { MasterViaIpcLoader } from "./manifestLoader";
import { hasStitchedAd } from "./twitchAds";
import { DvrPlaylistLoader, firstVariantUrl, parseSegments, positionForWall, type TimedSegment } from "./dvrPlaylist";
import type { EngineHandlers, PlaybackEngine, PlaybackEvent, PlaybackMode, Quality, QualityPreference } from "./playbackEngine";

export type { EngineHandlers, PlaybackMode, Quality, QualityPreference } from "./playbackEngine";

/**
 * Where playback starts, in seconds from the live edge (the latency reducer moves it closer). Low latency: the edge includes two
 * segments still being encoded, so anything much nearer would start with an empty buffer.
 */
const LIVE_OFFSET_S = { low: 6, normal: 9 } as const;
/**
 * Beyond this, hls.js jumps to the live edge. A last resort (long pause or
 * outage): the latency reducer skips ahead long before. Kept well above
 * normal values, as a stall shouldn't turn into a loop of seeks.
 */
const MAX_LATENCY_S = { low: 30, normal: 40 } as const;

/** Seeking to within this many seconds of the live edge just returns to live. */
const AT_LIVE_S = 3;
/** Rewinding inside the live playlist keeps this far from its oldest end. */
const LIVE_WINDOW_MARGIN_S = 2;
/** Smoothing of the delay at the live edge (per sample, 4 samples a second). */
const LIVE_DELAY_SMOOTHING = 0.05;
/** A rewound live player this close to the edge counts as live again. */
const BACK_AT_LIVE_S = 1.5;
/** The recording's end is a snapshot; seeks stay this far before it. */
const DVR_END_MARGIN_S = 3;
/** A seek has arrived once the frame on screen is this close to its target. */
const SEEK_ARRIVED_MS = 4_000;
/** A seek target that playback never reaches stops being shown after this long. */
const SEEK_GIVE_UP_MS = 20_000;
/** Width of the frame held on screen while switching sources. */
const FROZEN_FRAME_WIDTH = 960;

/** A paused player buffers this far ahead, then stops downloading. */
const PAUSED_BUFFER_S = 20;
/**
 * A paused player stops downloading after this long even short of `PAUSED_BUFFER_S` (the IVS live playlist holds only
 * ~33 s, and the paused position must not leave it while still loading).
 */
const PAUSED_LOAD_LIMIT_MS = 20_000;

/** Two media errors within this window escalate to the next recovery step. */
const MEDIA_RECOVERY_WINDOW_MS = 10_000;
/**
 * On a segment error hls.js drops a chosen quality to auto (and so to a lower
 * one). The choice comes back after this long without errors, doubling per
 * fallback up to the cap, so a network that can't carry it doesn't stall on repeat.
 */
const RESTORE_CHOICE_MS = 20_000;
const MAX_RESTORE_CHOICE_MS = 5 * 60_000;

function labelFor(level: Level): string {
  const fps = level.frameRate ? Math.round(level.frameRate) : 0;
  return fps > 30 ? `${level.height}p${fps}` : `${level.height}p`;
}

/** Above this, a computed latency is treated as a measurement error. */
const MAX_PLAUSIBLE_LATENCY_S = 120;

/**
 * IVS master playlists carry `#EXT-X-SESSION-DATA:DATA-ID="SERVER-TIME",VALUE="<epoch s>"`.
 * Returns server minus local clock in ms, or null if absent/invalid.
 */
export function serverClockOffset(serverTime: unknown, localNowMs: number): number | null {
  const seconds = typeof serverTime === "string" ? Number(serverTime) : NaN;
  return Number.isFinite(seconds) && seconds > 0 ? seconds * 1000 - localNowMs : null;
}

export function endToEndLatency(localNowMs: number, clockOffsetMs: number, playingDateMs: number): number | null {
  const latency = (localNowMs + clockOffsetMs - playingDateMs) / 1000;
  return latency > 0 && latency < MAX_PLAUSIBLE_LATENCY_S ? latency : null;
}

/**
 * Live hls.js tuning. On Linux (WebKitGTK / GStreamer MSE), `progressive: true` appends partial mid-segment chunks
 * into GStreamer's appsrc, which causes missing keyframes (grey P-frames), audio dropouts, and stall loops. Keep
 * `liveMaxLatencyDuration` at the 30 s default: Kick IVS declares `EXT-X-TARGETDURATION: 6`, so hls.js clamps
 * `liveSyncPosition` to `edge - 6 s`; setting `liveMaxLatencyDuration: 6` caused a perpetual seek-flicker loop.
 *
 * macOS uses WKWebView (WebKit) too; use the same conservative non-progressive buffering to avoid MSE stalls/lag.
 */
export function liveHlsOptions(lowLatency: boolean, p: Platform = platform): Partial<HlsConfig> {
  if (p === "linux" || p === "macos") {
    return {
      progressive: false,
      // With `progressive: false` and inlined IVS prefetch segments, `levelDetails.edge` sits one full segment ahead
      // of the last completed segment (up to ~4.17 s for OBS Auto 250-frame @ 60fps keyframes). Starting 9 s behind
      // `edge` lands ~4.8 s behind the last completed segment on 4.17 s streams (zero startup stall), while the
      // segment-aware startup trim / seek-only reducer pulls 2 s streams closer safely.
      liveSyncDuration: LIVE_OFFSET_S.normal,
      maxBufferLength: 20,
      maxMaxBufferLength: 40,
      nudgeMaxRetry: 10,
    };
  }
  return {
    // Append segment data as it streams in, so the buffer grows smoothly instead
    // of in 2 s steps — required to sit close to the live edge.
    progressive: lowLatency,
    maxBufferLength: 12,
    maxMaxBufferLength: 30,
  };
}

export { linuxLiveHeadroom } from "./latencyReducer";

const LINUX_STARTUP_TRIM_EXTRA_S = 2.0;
/** Number of post-`HAVE_FUTURE_DATA` sample ticks (~3 s at 250 ms) before retiring the startup trim check. */
const LINUX_STARTUP_TRIM_CHECKS = 12;
/**
 * Live playlist loads (the initial one included) required before the startup trim: hls.js `computeReloadInterval`
 * waits `targetduration` (6 s on IVS) before the first refresh, so trimming earlier leaves a buffer that runs dry
 * before more segments are announced.
 */
const LINUX_TRIM_MIN_LEVEL_LOADS = 2;

/** Typical segment duration (s) from the tail of a live playlist's fragments, or null if unavailable. */
export function observedSegmentDuration(fragments: readonly { duration?: number }[]): number | null {
  let max = 0;
  const start = Math.max(0, fragments.length - 4);
  for (let i = start; i < fragments.length; i++) {
    const d = fragments[i]?.duration;
    if (typeof d === "number" && Number.isFinite(d) && d > 0.5 && d <= 12 && d > max) max = d;
  }
  return max > 0 ? max : null;
}

/**
 * One-shot startup live-edge trim for Linux low-latency playback. Once playback starts more than `headroom + 2 s`
 * behind the buffered end, trim once to `headroom` behind live (leaving >= 1 full segment + 1 s trough); the
 * reducer's rare skip handles later drift.
 */
export function linuxStartupLiveTarget(
  currentTime: number,
  bufferedEnd: number | null,
  liveLevelLoads: number,
  p: Platform = platform,
  segmentDuration: number | null = null,
): number | null {
  if (
    p !== "linux" ||
    liveLevelLoads < LINUX_TRIM_MIN_LEVEL_LOADS ||
    bufferedEnd === null ||
    !Number.isFinite(bufferedEnd) ||
    !Number.isFinite(currentTime)
  )
    return null;
  const headroom = linuxLiveHeadroom(segmentDuration);
  if (bufferedEnd - currentTime <= headroom + LINUX_STARTUP_TRIM_EXTRA_S) return null;
  return bufferedEnd - headroom;
}

/** Seek target for Linux `goLive()` while already live: keeps segment-aware headroom behind `bufferedEnd`. */
export function linuxGoLiveTarget(
  sync: number | null | undefined,
  bufferedEnd: number | null,
  segmentDuration: number | null = null,
): number | null {
  const validSync = sync != null && Number.isFinite(sync) ? sync : null;
  if (bufferedEnd !== null && Number.isFinite(bufferedEnd)) {
    return Math.max(validSync ?? 0, bufferedEnd - linuxLiveHeadroom(segmentDuration));
  }
  return validSync;
}

/**
 * Whether to snapshot the current video frame onto a canvas poster right before tearing down the HLS pipeline.
 * On Linux (WebKitGTK / GstGL), synchronous `drawImage(video)` immediately followed by `hls.destroy()` can crash
 * `libgstgl` inside NVIDIA EGL (`SIGFPE`); skipping the cosmetic poster avoids the teardown race.
 */
export function shouldHoldLastFrame(p: Platform = platform): boolean {
  return p !== "linux";
}

/** Highest level not above the preferred height; falls back to the lowest level. */
export function pickLevel(qualities: readonly Quality[], preference: QualityPreference): number {
  if (preference === "auto" || qualities.length === 0) return -1;
  const sorted = [...qualities].sort((a, b) => b.height - a.height);
  return (sorted.find((q) => q.height <= preference) ?? sorted[sorted.length - 1])?.level ?? -1;
}

/**
 * Owns one hls.js instance for one <video>. Tuned for long sessions: the back
 * buffer is evicted, so memory stays flat over hours.
 */
export class HlsEngine implements PlaybackEngine {
  readonly kind = "hls";
  private hls: Hls | null = null;
  private qualities: Quality[] = [];
  private preference: QualityPreference;
  private audioOnly = false;
  /** Rendition height while audio only is on; falls back to the lowest. */
  private audioHeight = 160;
  private readonly lowLatency: boolean;
  private lastMediaErrorAt = 0;
  private mediaRecoveryStep = 0;
  private lastErrorAt = 0;
  /** Times hls.js dropped the chosen quality since the user last picked one. */
  private fallbacks = 0;
  /** Server clock minus local clock (local clocks can be seconds off). Kept across loads. */
  private clockOffsetMs: number | null = null;
  private liveUrl: string | null = null;
  private recordingUrl: string | null = null;
  private currentMode: PlaybackMode = "live";
  /** The user stepped back inside the live playlist (the reducer must not undo it). */
  private rewound = false;
  /** Delay at the live edge (encoder, ingest, transcoding): what "live" means for this stream. */
  private liveDelayS: number | null = null;
  /** Wall-clock target to apply once a live load has buffered. */
  private pendingWallMs: number | null = null;
  /** Bumped on every load, so an outdated async recording load is dropped. */
  private loadId = 0;
  /** A recording load is on its way (the old stream keeps playing until it's ready). */
  private dvrLoading = false;
  /**
   * Where the user asked to be (wall clock, ms), shown until playback gets
   * there, so the seek bar doesn't snap back while the new position loads.
   */
  private seekTarget: { wallMs: number; at: number } | null = null;
  /** The recording's first variant playlist (its segment timeline), resolved once. */
  private variantFor: { master: string; variant: string } | null = null;
  /** Linux only: whether we already performed or retired the one-shot startup trim near the live edge. */
  private linuxLiveTrimmed = false;
  /** Linux only: consecutive post-`HAVE_FUTURE_DATA` sample ticks without needing a startup trim. */
  private linuxTrimChecks = 0;
  /** Live playlist loads since `loadLive` (gates the Linux startup trim). */
  private liveLevelLoads = 0;
  /** Observed live HLS segment duration in seconds (e.g. ~2.0 s or ~4.17 s on Kick), or null before first playlist. */
  private segmentDurationS: number | null = null;
  /** Loading was stopped by `syncLoading` because playback is paused. */
  private loadingPaused = false;
  /** When playback was paused (`performance.now()`), or null while it plays. */
  private pausedSince: number | null = null;
  /** hls.js's `maxBufferLength` while playing, put back on resume. */
  private playingBufferLength = 0;
  /** Re-checks the paused-loading time limit when no fragment arrives to trigger it. */
  private pausedLimitTimer: ReturnType<typeof setTimeout> | undefined;
  /** Removes the video listeners added in the constructor. */
  private readonly listeners = new AbortController();

  constructor(
    private readonly video: HTMLVideoElement,
    private handlers: EngineHandlers,
    options: { preference: QualityPreference; lowLatency: boolean },
  ) {
    this.preference = options.preference;
    this.lowLatency = options.lowLatency;
    for (const name of ["pause", "play", "seeking", "seeked"] as const) {
      video.addEventListener(name, () => this.syncLoading(), { signal: this.listeners.signal });
    }
  }

  /**
   * Paused, the player buffers up to `PAUSED_BUFFER_S` ahead (so resuming plays at once) and then downloads nothing more.
   * Otherwise, once the paused position slides out of the live playlist, hls.js loads from the live edge, which never
   * fills the buffer at the paused position: it downloads the stream at full rate for as long as the player stays paused.
   */
  private syncLoading(): void {
    const hls = this.hls;
    if (!hls) return;
    const video = this.video;
    const paused = video.paused && !video.seeking;
    if (paused && this.pausedSince === null) {
      this.pausedSince = performance.now();
      this.playingBufferLength = hls.config.maxBufferLength;
      hls.config.maxBufferLength = Math.max(this.playingBufferLength, PAUSED_BUFFER_S);
      // The time limit is otherwise only checked when a fragment buffers: make sure it fires even if none does.
      clearTimeout(this.pausedLimitTimer);
      this.pausedLimitTimer = setTimeout(() => this.syncLoading(), PAUSED_LOAD_LIMIT_MS + 50);
    } else if (!paused && this.pausedSince !== null) {
      this.pausedSince = null;
      clearTimeout(this.pausedLimitTimer);
      this.pausedLimitTimer = undefined;
      hls.config.maxBufferLength = this.playingBufferLength;
    }
    const idle =
      this.pausedSince !== null &&
      video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA &&
      // The live edge grows the buffer by 1 s a second; the time limit stops it before the paused position leaves the playlist.
      ((bufferAhead(video) ?? 0) >= PAUSED_BUFFER_S || performance.now() - this.pausedSince >= PAUSED_LOAD_LIMIT_MS);
    if (idle === this.loadingPaused) return;
    this.loadingPaused = idle;
    if (idle) hls.stopLoad();
    // From where the video is (a seek may have just moved it); no seek of its own.
    else hls.startLoad(video.currentTime, true);
  }

  static isSupported(): boolean {
    return Hls.isSupported();
  }

  play(): Promise<void> {
    return this.video.play();
  }

  pause(): void {
    this.video.pause();
  }

  get paused(): boolean {
    return this.video.paused;
  }

  setVolume(volume: number, muted: boolean): void {
    this.video.volume = volume;
    this.video.muted = muted;
  }

  setRate(rate: number): void {
    this.video.playbackRate = rate;
  }

  get rate(): number {
    return this.video.playbackRate;
  }

  bufferAhead(): number | undefined {
    return bufferAhead(this.video);
  }

  on(event: PlaybackEvent, cb: () => void): () => void {
    const names = event === "time" ? (["timeupdate", "seeking"] as const) : ([event] as const);
    for (const name of names) this.video.addEventListener(name, cb);
    return () => {
      for (const name of names) this.video.removeEventListener(name, cb);
    };
  }

  /** Plays the live stream from its edge. */
  load(url: string): void {
    this.liveUrl = url;
    this.loadLive(null);
  }

  private loadLive(targetWallMs: number | null): void {
    const url = this.liveUrl;
    if (!url) return;
    this.holdLastFrame();
    this.teardown();
    this.currentMode = "live";
    this.rewound = false;
    this.linuxLiveTrimmed = false;
    this.linuxTrimChecks = 0;
    this.liveLevelLoads = 0;
    this.segmentDurationS = null;
    this.pendingWallMs = targetWallMs;
    if (targetWallMs === null) this.seekTarget = null;
    const hls = new Hls({
      pLoader: MasterViaIpcLoader,
      fLoader: EncoderAwareFragmentLoader,
      enableWorker: true,
      lowLatencyMode: this.lowLatency,
      // IVS sends ~2 s segments but declares a 6 s target duration, so the
      // segment-count based defaults would sit 12+ s behind. Use seconds instead.
      liveSyncDuration: this.lowLatency ? LIVE_OFFSET_S.low : LIVE_OFFSET_S.normal,
      liveMaxLatencyDuration: this.lowLatency ? MAX_LATENCY_S.low : MAX_LATENCY_S.normal,
      // Playback rate and the reaction to stalls are owned by the latency reducer
      // (NativePlayer). hls.js would add 1 s of target latency per stall, for good.
      maxLiveSyncPlaybackRate: 1,
      liveSyncOnStallIncrease: 0,
      ...liveHlsOptions(this.lowLatency),
      backBufferLength: 30,
      startLevel: -1,
      capLevelToPlayerSize: false,
    });
    this.attach(hls, url);
  }

  /** The recording of the ongoing broadcast, used to rewind past the live playlist. */
  setRecording(url: string | null): void {
    this.recordingUrl = url;
  }

  get mode(): PlaybackMode {
    return this.currentMode;
  }

  get canRewind(): boolean {
    return this.recordingUrl !== null;
  }

  /** The recording of the ongoing broadcast, which the rewind bar can show pictures from. */
  get recordingSource(): string | null {
    return this.recordingUrl;
  }

  /** Watching behind live on purpose: playback must not be steered toward the edge. */
  get timeshifted(): boolean {
    return this.currentMode === "dvr" || this.rewound || this.dvrLoading || this.pendingWallMs !== null;
  }

  /** Where the seek bar and the time readout are (wall clock, ms): a pending seek's target, else what's on screen. */
  get displayPosition(): number {
    if (this.seekTarget) return this.seekTarget.wallMs;
    return this.timeshifted ? (this.position ?? this.liveEdge) : this.liveEdge;
  }

  /** Server time now (ms). */
  get serverNow(): number {
    return Date.now() + (this.clockOffsetMs ?? 0);
  }

  /** Wall clock of the frame on screen (ms), or null. */
  get position(): number | null {
    return this.hls?.playingDate?.getTime() ?? null;
  }

  /** Wall clock of the newest frame that can be watched (ms). */
  get liveEdge(): number {
    return this.serverNow - (this.liveDelayS ?? 0) * 1000;
  }

  /**
   * Seconds behind the reachable live edge. Kick's own pipeline delay (the
   * newest segment is already seconds old when it's published) isn't counted:
   * 0 means as live as it gets. Null if unknown.
   */
  get behind(): number | null {
    if (!this.timeshifted) return 0;
    // Not via `latency`: it rejects anything over two minutes as a bad measurement.
    if (!this.seekTarget && this.position === null) return null;
    return Math.max(0, (this.liveEdge - this.displayPosition) / 1000);
  }

  get segmentDuration(): number | null {
    return this.segmentDurationS;
  }

  /**
   * Called a few times a second: learns the stream's delay at the live edge. Returns true when it moved the playhead
   * (the startup trim), so the caller skips this tick's steering: its buffer reading predates the seek.
   */
  sample(): boolean {
    this.settleSeekTarget();
    if (
      platform === "linux" &&
      this.lowLatency &&
      this.currentMode === "live" &&
      !this.timeshifted &&
      !this.linuxLiveTrimmed &&
      !this.video.paused &&
      !this.video.seeking &&
      this.video.readyState >= HTMLMediaElement.HAVE_FUTURE_DATA &&
      this.video.buffered.length > 0
    ) {
      const bufferedEnd = this.video.buffered.end(this.video.buffered.length - 1);
      const target = linuxStartupLiveTarget(this.video.currentTime, bufferedEnd, this.liveLevelLoads, platform, this.segmentDurationS);
      if (target !== null) {
        this.linuxLiveTrimmed = true;
        const hls = this.hls;
        this.video.addEventListener(
          "seeked",
          () => {
            if (this.hls === hls && this.video.paused) void this.video.play().catch(() => undefined);
          },
          { once: true },
        );
        this.video.currentTime = target;
        void this.video.play().catch(() => undefined);
        return true;
      }
      if (this.liveLevelLoads >= LINUX_TRIM_MIN_LEVEL_LOADS) this.linuxTrimChecks += 1;
      if (this.linuxTrimChecks >= LINUX_STARTUP_TRIM_CHECKS) this.linuxLiveTrimmed = true;
    }
    const latency = this.latency;
    if (latency === null) return false;
    if (!this.timeshifted && !this.video.paused && !this.video.seeking) {
      this.liveDelayS = this.liveDelayS === null ? latency : this.liveDelayS + (latency - this.liveDelayS) * LIVE_DELAY_SMOOTHING;
    } else if (this.rewound && latency - (this.liveDelayS ?? 0) < BACK_AT_LIVE_S) {
      this.rewound = false; // hls.js jumped back to live by itself
    }
    return false;
  }

  /** Steps through time from where the seek bar is (repeated presses add up while loading); positive is toward live. */
  seekBy(seconds: number): void {
    this.seekToWall(this.displayPosition + seconds * 1000);
  }

  /** Shows the frame captured at `wallMs`: from the live playlist if it reaches back that far, else from the recording. */
  seekToWall(wallMs: number): void {
    if (wallMs >= this.liveEdge - AT_LIVE_S * 1000) {
      this.returnToLive();
      return;
    }
    this.seekTarget = { wallMs, at: performance.now() };
    const details = this.hls?.latestLevelDetails;
    const target = details ? positionForWall(details.fragments, wallMs) : null;
    if (this.currentMode === "live") {
      if (target !== null && this.insideLiveWindow(target)) {
        this.video.currentTime = target;
        this.rewound = true;
        return;
      }
    } else if (target !== null && details) {
      const end = details.edge - DVR_END_MARGIN_S;
      if (target <= end) {
        this.video.currentTime = target;
        return;
      }
      // Newer than the recording so far: its end if that's still ahead, else the live playlist.
      if (end - this.video.currentTime > 2) this.video.currentTime = end;
      else this.loadLive(wallMs);
      return;
    }
    if (this.recordingUrl) void this.loadDvr(this.recordingUrl, wallMs);
  }

  /**
   * Back to live without reloading: from a rewind, forward to the edge; from
   * the recording, a fresh live load. Does nothing if already live.
   */
  returnToLive(): void {
    this.seekTarget = null;
    if (this.currentMode === "dvr" || this.dvrLoading) {
      this.loadLive(null);
      return;
    }
    if (!this.rewound) return;
    this.rewound = false;
    const target = this.hls?.liveSyncPosition;
    if (target != null && Number.isFinite(target)) this.video.currentTime = Math.max(target, this.video.currentTime);
  }

  /**
   * Jump to live: reloads the live stream, so playback restarts at the edge
   * with an empty buffer (a seek would stay on what's already buffered).
   * On Linux (WebKitGTK / GstGL), seeking to `liveSyncPosition` while already live avoids synchronously tearing down
   * and recreating the hardware GStreamer GL context on the same `<video>`.
   */
  goLive(): void {
    if (platform === "linux" && this.currentMode === "live" && this.hls) {
      this.seekTarget = null;
      this.rewound = false;
      const sync = this.hls.liveSyncPosition;
      const bufferedEnd = this.video.buffered.length > 0 ? this.video.buffered.end(this.video.buffered.length - 1) : null;
      const target = linuxGoLiveTarget(sync, bufferedEnd, this.segmentDurationS);
      if (target != null && Number.isFinite(target) && target > this.video.currentTime) {
        this.video.currentTime = target;
        void this.video.play().catch(() => undefined);
        return;
      }
      if (target != null && Number.isFinite(target)) {
        void this.video.play().catch(() => undefined);
        return;
      }
    }
    this.loadLive(null);
    void this.video.play().catch(() => undefined);
  }

  /**
   * Switching sources empties the <video>; its poster keeps the last frame on
   * screen (under the spinner) instead of a black flash until the new one plays.
   */
  private holdLastFrame(): void {
    if (!shouldHoldLastFrame()) return;
    const { video } = this;
    if (video.readyState < HTMLMediaElement.HAVE_CURRENT_DATA || video.videoWidth === 0) return;
    try {
      const canvas = document.createElement("canvas");
      canvas.width = FROZEN_FRAME_WIDTH;
      canvas.height = Math.round((FROZEN_FRAME_WIDTH * video.videoHeight) / video.videoWidth);
      canvas.getContext("2d")?.drawImage(video, 0, 0, canvas.width, canvas.height);
      video.poster = canvas.toDataURL("image/jpeg", 0.8);
      video.addEventListener("playing", () => video.removeAttribute("poster"), { once: true });
    } catch {
      // No frame to hold: a black frame for a moment it is.
    }
  }

  /** The pending seek is done once the frame on screen is near it (or it's clearly not coming). */
  private settleSeekTarget(): void {
    const target = this.seekTarget;
    if (!target || this.dvrLoading || this.pendingWallMs !== null) return;
    const position = this.position;
    const arrived = position !== null && !this.video.seeking && Math.abs(position - target.wallMs) < SEEK_ARRIVED_MS;
    if (arrived || performance.now() - target.at > SEEK_GIVE_UP_MS) this.seekTarget = null;
  }

  private insideLiveWindow(position: number): boolean {
    const { seekable } = this.video;
    if (seekable.length === 0) return false;
    const start = seekable.start(0) + LIVE_WINDOW_MARGIN_S;
    const end = seekable.end(seekable.length - 1);
    // hls.js jumps to live beyond its max latency; stay clear of it.
    const maxBehind = (this.lowLatency ? MAX_LATENCY_S.low : MAX_LATENCY_S.normal) - 5;
    return position >= start && end - position <= maxBehind;
  }

  /** Arriving from the recording at a time the live playlist still holds. */
  private applyPendingWall(): void {
    const wallMs = this.pendingWallMs;
    const details = this.hls?.latestLevelDetails;
    if (wallMs === null || !details) return;
    this.pendingWallMs = null;
    const target = positionForWall(details.fragments, wallMs);
    if (target !== null && this.insideLiveWindow(target)) {
      this.video.currentTime = target;
      this.rewound = true;
    } else {
      this.seekTarget = null;
    }
  }

  /**
   * Finds the position in the recording first, then switches over with
   * hls.js starting right there: the current stream plays until then, and no
   * segment is downloaded for the wrong spot.
   */
  private async loadDvr(url: string, wallMs: number): Promise<void> {
    const id = ++this.loadId;
    this.dvrLoading = true;
    let segments: TimedSegment[] = [];
    try {
      if (this.variantFor?.master !== url) {
        const master = await (await fetch(url, { cache: "no-store" })).text();
        const variant = firstVariantUrl(master, url);
        this.variantFor = variant ? { master: url, variant } : null;
      }
      if (this.variantFor) segments = parseSegments(await (await fetch(this.variantFor.variant, { cache: "no-store" })).text());
    } catch {
      // the recording is unreachable: stay where we are
    }
    if (id !== this.loadId) return;
    this.dvrLoading = false;
    if (segments.length === 0) {
      this.seekTarget = null;
      return;
    }
    this.holdLastFrame();
    const last = segments[segments.length - 1];
    const end = last ? last.start + last.duration - DVR_END_MARGIN_S : 0;
    const start = Math.max(0, Math.min(end, positionForWall(segments, wallMs) ?? 0));

    this.teardown(id);
    this.currentMode = "dvr";
    this.rewound = false;
    this.pendingWallMs = null;
    const hls = new Hls({
      pLoader: DvrPlaylistLoader,
      enableWorker: true,
      startPosition: start,
      maxBufferLength: 30,
      maxMaxBufferLength: 60,
      backBufferLength: 30,
      startLevel: -1,
      capLevelToPlayerSize: false,
    });
    this.attach(hls, url);
  }

  private attach(hls: Hls, url: string): void {
    this.hls = hls;
    // A new hls.js instance loads with its own config; a pause carried over is taken up again on its first fragment.
    this.loadingPaused = false;
    this.pausedSince = null;
    // Dev only: lets playback be inspected over CDP.
    if (import.meta.env.DEV) (window as unknown as { __hls?: Hls }).__hls = hls;

    hls.on(Events.MANIFEST_PARSED, (_event, data) => {
      this.qualities = data.levels
        .map((level, index) => ({ level: index, height: level.height, label: labelFor(level) }))
        .filter((q) => q.height > 0)
        .sort((a, b) => b.height - a.height);
      this.handlers.onQualities(this.qualities);
      this.applyPreference();
    });
    hls.on(Events.MANIFEST_LOADED, (_event, data) => {
      // The recording's master has no server time; keep the live stream's.
      this.clockOffsetMs = serverClockOffset(data.sessionData?.["SERVER-TIME"]?.VALUE, Date.now()) ?? this.clockOffsetMs;
    });
    hls.on(Events.LEVEL_SWITCHED, (_event, data) => this.handlers.onLevelPlaying(data.level));
    let ad = false;
    hls.on(Events.LEVEL_LOADED, (_event, data) => {
      if (this.currentMode === "live") this.liveLevelLoads += 1;
      const observed = observedSegmentDuration(data.details.fragments);
      if (observed !== null) this.segmentDurationS = observed;
      if (this.handlers.onAd) {
        const now = hasStitchedAd(data.details.dateRanges);
        if (now !== ad) this.handlers.onAd?.((ad = now));
      }
    });
    hls.on(Events.FRAG_BUFFERED, (_event, data) => {
      const d = data.frag?.duration;
      if (this.segmentDurationS === null && typeof d === "number" && Number.isFinite(d) && d > 0.5 && d <= 12) {
        this.segmentDurationS = d;
      }
      this.mediaRecoveryStep = 0;
      this.applyPendingWall();
      this.restoreChoice();
      // A source loaded while paused (a seek into the recording) stops once its frame is there.
      this.syncLoading();
    });
    hls.on(Events.ERROR, (_event, data) => this.onError(data));

    hls.loadSource(url);
    hls.attachMedia(this.video);
  }

  setPreference(preference: QualityPreference): void {
    this.preference = preference;
    this.fallbacks = 0;
    this.applyPreference();
  }

  /** Puts the chosen quality back once hls.js has switched it to auto after an error and playback has been clean since. */
  private restoreChoice(): void {
    const hls = this.hls;
    const wanted = pickLevel(this.qualities, this.audioOnly ? this.audioHeight : this.preference);
    if (!hls || wanted === -1 || !hls.autoLevelEnabled) return;
    const wait = Math.min(MAX_RESTORE_CHOICE_MS, RESTORE_CHOICE_MS * 2 ** this.fallbacks);
    if (performance.now() - this.lastErrorAt < wait) return;
    this.fallbacks += 1;
    hls.loadLevel = wanted;
  }

  /**
   * Kick has no audio-only rendition: listening mode downloads the quality
   * picked for it (160p is ~0.25 Mb/s) until turned off, then the preference applies again.
   */
  setAudioOnly(audioOnly: boolean, height = this.audioHeight): void {
    this.audioOnly = audioOnly;
    this.audioHeight = height;
    this.applyPreference();
  }

  /**
   * Seconds between what the broadcaster sent and what's on screen: server
   * clock minus the program date-time of the playing frame. Falls back to
   * hls.js's distance from the playlist edge. Null if unknown.
   */
  get latency(): number | null {
    const playing = this.hls?.playingDate;
    if (playing && this.clockOffsetMs !== null) {
      return endToEndLatency(Date.now(), this.clockOffsetMs, playing.getTime());
    }
    const edge = this.hls?.latency;
    return edge !== undefined && Number.isFinite(edge) && edge > 0 ? edge : null;
  }

  destroy(): void {
    this.listeners.abort();
    clearTimeout(this.pausedLimitTimer);
    this.teardown();
  }

  /**
   * The engine changes hands (the channel page's player becoming a multistream tile, see playerHandoff): its events go to
   * `handlers` from now on, and what it already knows (the qualities, the level playing) is told again.
   */
  rebind(handlers: EngineHandlers): void {
    this.handlers = handlers;
    if (this.qualities.length > 0) handlers.onQualities(this.qualities);
    const level = this.hls?.currentLevel ?? -1;
    if (level >= 0) handlers.onLevelPlaying(level);
  }

  get isLowLatency(): boolean {
    return this.lowLatency;
  }

  private applyPreference(): void {
    if (!this.hls || this.qualities.length === 0) return;
    // `loadLevel` only changes what's downloaded next: what's buffered plays out
    // and the new quality follows seamlessly, ~1–2 s later at low latency.
    // (`currentLevel` would flush the buffer and stall while it refills.)
    this.hls.loadLevel = pickLevel(this.qualities, this.audioOnly ? this.audioHeight : this.preference);
  }

  private onError(data: ErrorData): void {
    this.lastErrorAt = performance.now();
    if (!data.fatal || !this.hls) return;
    if (data.type === ErrorTypes.MEDIA_ERROR) {
      const now = performance.now();
      this.mediaRecoveryStep = now - this.lastMediaErrorAt < MEDIA_RECOVERY_WINDOW_MS ? this.mediaRecoveryStep + 1 : 0;
      this.lastMediaErrorAt = now;
      if (this.mediaRecoveryStep === 0) {
        this.hls.recoverMediaError();
        return;
      }
      if (this.mediaRecoveryStep === 1) {
        this.hls.swapAudioCodec();
        this.hls.recoverMediaError();
        return;
      }
    }
    // Network errors (incl. expired playback token), or media errors that recovery
    // didn't fix: start over with a freshly signed URL.
    this.teardown();
    this.handlers.onNeedsNewSource();
  }

  /** `loadId` is passed by a load that already claimed its id (the async recording load). */
  private teardown(loadId?: number): void {
    if (loadId === undefined) {
      this.loadId += 1;
      this.dvrLoading = false;
    }
    this.hls?.destroy();
    this.hls = null;
    this.qualities = [];
  }
}
