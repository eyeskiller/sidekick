import { call } from "@/lib/ipc";
import { platform as currentPlatform, type Platform } from "@/lib/platform";
import type { ReducerMode } from "./latencyReducer";

export type EngineKind = "hls" | "mpv";
export type VideoEngineSetting = "native" | "webkit";

/**
 * Which engine plays a live stream in the main player: the native one (libmpv, Linux only) for Kick when it can run and the
 * setting allows it; hls.js in a `<video>` everywhere else (Twitch, Windows, no libmpv).
 */
export function chooseEngine(o: {
  platform: Platform;
  isKick: boolean;
  nativeAvailable: boolean;
  setting: VideoEngineSetting;
}): EngineKind {
  return o.platform === "linux" && o.isKick && o.nativeAvailable && o.setting === "native" ? "mpv" : "hls";
}

/**
 * How the latency reducer steers each engine. hls.js on Linux/macOS only skips (rate stays 1×): each `playbackRate` write is a flushing
 * MSE seek in the platform media stack. mpv changes its speed without a flush, so it catches up continuously like WebView2 does.
 */
export function reducerModeFor(kind: EngineKind, p: Platform = currentPlatform): ReducerMode {
  if (kind === "mpv") return "continuous";
  return p === "linux" || p === "macos" ? "seekOnly" : "continuous";
}

/** Only a `true` is kept: a window that starts hidden says false until it is first shown (no GL context before that). */
let availableCache = false;
/** The native player failed to start in this app session (e.g. no GL render context): hls.js from now on. */
let failed = false;

/** Whether the native player can play right now (libmpv loaded and its render context created). */
export async function nativePlayerAvailable(): Promise<boolean> {
  if (failed) return false;
  if (availableCache) return true;
  const available = await call<boolean>("native_player_available").catch(() => false);
  if (available) availableCache = true;
  return available && !failed;
}

/** The native player hit a fatal error: the rest of this session plays through hls.js. */
export function markNativePlayerFailed(): void {
  failed = true;
  availableCache = false;
}

/**
 * The engine right away when it doesn't wait on the backend's (async) answer, else null. Off Linux, for Twitch or with the
 * setting on WebKit it is "hls" without asking anything.
 */
export function engineKnownNow(o: { platform: Platform; isKick: boolean; setting: VideoEngineSetting }): EngineKind | null {
  if (failed || chooseEngine({ ...o, nativeAvailable: true }) === "hls") return "hls";
  return availableCache ? "mpv" : null;
}
