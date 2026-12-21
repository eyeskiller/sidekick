import { create } from "zustand";
import type { Settings } from "@/features/settings/settings";
import { t } from "@/i18n";

export type Platform = "windows" | "linux" | "macos" | "other";

/** The OS the webview runs on, read from its user agent: WebView2 says "Windows NT", WebKitGTK says "Linux" (and Android also says it, hence the exclusion), macOS says "Macintosh" / "Mac OS X". */
export function platformFrom(userAgent: string): Platform {
  if (userAgent.includes("Windows NT")) return "windows";
  if (userAgent.includes("Macintosh") || userAgent.includes("Mac OS X")) return "macos";
  if (userAgent.includes("Linux") && !userAgent.includes("Android")) return "linux";
  return "other";
}

export const platform: Platform = platformFrom(typeof navigator === "undefined" ? "" : navigator.userAgent);

/**
 * Where secrets are kept on this OS, for copy that tells the user so ("kept in {store}"). Translated, so a Czech sentence holds no
 * English; the Czech is in the form that follows "uložený v". Windows copy names the store in its own sentences, so its name stays as is.
 */
export function secretStoreName(p: Platform = platform): string {
  if (p === "windows") return "Windows Credential Manager";
  if (p === "macos") return "Keychain";
  if (p === "linux") return t("your system keyring");
  return t("your system's credential store");
}

/**
 * Whether the in-app kick.com sign-in works here, as the backend answers it (`kick_login_available`): always on Windows/macOS, on Linux
 * only with an installed browser to run the login in. Off Linux it is true before the answer arrives; on
 * Linux it is false until then, so nothing offers a sign-in that may not work.
 */
export const useKickLogin = create<{ available: boolean }>(() => ({ available: platform !== "linux" }));

/**
 * How "Sign in" signs in. The kick.com sign-in also captures the website session (follows): on Windows/macOS in an app window, on Linux
 * in an installed browser (Kick's bot protection answers 429 inside WebKitGTK). Without it (no browser installed) the OAuth-only
 * browser sign-in is all there is.
 */
export function defaultSignInVia(available: boolean = useKickLogin.getState().available): "app" | "browser" {
  return available ? "app" : "browser";
}

/** The OS as the user's copy should call it, translated like `secretStoreName`. */
export function osName(p: Platform = platform): string {
  if (p === "windows") return "Windows";
  if (p === "macos") return "macOS";
  if (p === "linux") return t("Linux");
  return t("the system");
}

/**
 * The native notification sound for each choice in Settings → Notifications; `off` is null, which leaves the notification silent.
 * Windows takes the name of one of its own toast sounds, Linux the name of a freedesktop sound-theme event.
 */
export function notificationSoundName(choice: Settings["notificationSound"], p: Platform = platform): string | null {
  const sounds: Record<Settings["notificationSound"], string | null> =
    p === "linux"
      ? {
          default: "dialog-information",
          im: "message-new-instant",
          mail: "message-new-email",
          reminder: "alarm-clock-elapsed",
          sms: "message",
          off: null,
        }
      : { default: "Default", im: "IM", mail: "Mail", reminder: "Reminder", sms: "SMS", off: null };
  return sounds[choice];
}
