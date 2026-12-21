import { afterEach, describe, expect, it } from "vitest";
import { setLanguage, t } from "@/i18n";
import { defaultSignInVia, useKickLogin, notificationSoundName, osName, platformFrom, secretStoreName } from "./platform";

const CHOICES = ["default", "im", "mail", "reminder", "sms", "off"] as const;

describe("platformFrom", () => {
  it("tells Windows, Linux, macOS and the rest apart by user agent", () => {
    expect(platformFrom("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Edg/141.0")).toBe("windows");
    expect(platformFrom("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)")).toBe("linux");
    expect(platformFrom("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)")).toBe("macos");
    expect(platformFrom("Mozilla/5.0 (Linux; Android 14)")).toBe("other");
  });
});

describe("platform copy", () => {
  it("names the secret store and the OS", () => {
    expect(secretStoreName("windows")).toBe("Windows Credential Manager");
    expect(secretStoreName("macos")).toBe("Keychain");
    expect(secretStoreName("linux")).toBe("your system keyring");
    expect(secretStoreName("other")).toBe("your system's credential store");
    expect(osName("windows")).toBe("Windows");
    expect(osName("macos")).toBe("macOS");
    expect(osName("linux")).toBe("Linux");
    expect(osName("other")).toBe("the system");
  });
});

describe("defaultSignInVia", () => {
  it("signs in through the app when the backend says the kick.com sign-in is available, else through the browser", () => {
    expect(defaultSignInVia(true)).toBe("app");
    expect(defaultSignInVia(false)).toBe("browser");
  });

  it("follows the backend's answer once it is stored", () => {
    useKickLogin.setState({ available: false });
    expect(defaultSignInVia()).toBe("browser");
    useKickLogin.setState({ available: true });
    expect(defaultSignInVia()).toBe("app");
  });
});

describe("platform copy in Czech", () => {
  afterEach(() => setLanguage("en"));

  it("translates the Linux and other names and keeps the Windows ones", () => {
    setLanguage("cs");
    expect(secretStoreName("windows")).toBe("Windows Credential Manager");
    expect(osName("windows")).toBe("Windows");
    expect(secretStoreName("linux")).toBe("systémové klíčence");
    expect(secretStoreName("other")).toBe("systémovém úložišti pověření");
    expect(osName("linux")).toBe("Linux");
    expect(osName("other")).toBe("systém");
  });

  it("has Czech for the sentences the names go into", () => {
    setLanguage("cs");
    const sentences = [
      t(
        "This app talks to Kick through a developer app that you own. It takes about two minutes and you only do it once. Your Client Secret is kept in {store}.",
        { store: secretStoreName("linux") },
      ),
      t(
        "Signing in opens kick.com in an app window (Google sign-in works there). The kick.com session that syncs your follows is kept in {store} and gives this app full access to your account.",
        { store: secretStoreName("other") },
      ),
      t(
        "Signing in opens kick.com in your Firefox or Chromium (Google sign-in works there). The kick.com session that syncs your follows is kept in {store} and gives this app full access to your account.",
        { store: secretStoreName("linux") },
      ),
      t("Shows the alert in the app and in {os}, with the sound you chose", { os: osName("linux") }),
    ];
    for (const sentence of sentences) expect(sentence).not.toMatch(/ the |your|kept in/);
  });
});

describe("notificationSoundName", () => {
  it("uses Windows' own toast sounds on Windows", () => {
    expect(CHOICES.map((c) => notificationSoundName(c, "windows"))).toEqual(["Default", "IM", "Mail", "Reminder", "SMS", null]);
  });

  it("uses sound-theme event names on Linux", () => {
    expect(CHOICES.map((c) => notificationSoundName(c, "linux"))).toEqual([
      "dialog-information",
      "message-new-instant",
      "message-new-email",
      "alarm-clock-elapsed",
      "message",
      null,
    ]);
  });
});
