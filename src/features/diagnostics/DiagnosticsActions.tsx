import { useState } from "react";
import { Button } from "@/components/Button";
import { describeError } from "@/kick/errors";
import { platform } from "@/lib/platform";
import { copyDiagnostics, exportDiagnostics, openLogFolder, resetBrowserCache } from "./diagnostics";
import { t } from "@/i18n";

type Status = { kind: "idle" } | { kind: "done"; text: string } | { kind: "failed"; text: string };

/** Buttons that get the log to the developer: copy it, or save it as a file ready to attach. */
export function DiagnosticsActions({ size = "sm" }: { size?: "sm" | "md" }) {
  const [status, setStatus] = useState<Status>({ kind: "idle" });
  const [confirmReset, setConfirmReset] = useState(false);

  const run = (work: () => Promise<unknown>, done: string) => () => {
    setStatus({ kind: "idle" });
    setConfirmReset(false);
    work().then(
      () => setStatus({ kind: "done", text: done }),
      (error: unknown) => setStatus({ kind: "failed", text: describeError(error) }),
    );
  };

  return (
    <div className="flex flex-col gap-2">
      <div className="flex flex-wrap gap-2">
        <Button size={size} onClick={run(copyDiagnostics, t("Report copied. Paste it into your message."))}>
          {t("Copy report")}
        </Button>
        <Button size={size} onClick={run(exportDiagnostics, t("Report saved as diagnostics.txt in the log folder."))}>
          {t("Save report as file")}
        </Button>
        <Button size={size} variant="ghost" onClick={run(openLogFolder, "")}>
          {t("Open log folder")}
        </Button>
        {(platform === "windows" || platform === "macos") &&
          (confirmReset ? (
            <Button size={size} variant="primary" onClick={run(resetBrowserCache, t("Clearing browser cache and restarting…"))}>
              {t("Confirm cache reset & restart")}
            </Button>
          ) : (
            <Button size={size} variant="ghost" onClick={() => setConfirmReset(true)}>
              {t("Clear browser cache")}
            </Button>
          ))}
      </div>
      {confirmReset && (
        <p className="text-xs text-fog">
          {platform === "windows"
            ? t("Clears WebView2 cache and restarts SideKick. Fixes stuck sign-in without losing your settings or saved accounts.")
            : t("Clears the webview cache and restarts SideKick. Fixes stuck sign-in without losing your settings or saved accounts.")}
        </p>
      )}
      {status.kind !== "idle" && status.text && (
        <p className={status.kind === "failed" ? "text-xs text-alert" : "text-xs text-fog"} role="status">
          {status.text}
        </p>
      )}
    </div>
  );
}
