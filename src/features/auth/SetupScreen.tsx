import { openExternal } from "@/lib/open";
import type { ReactNode } from "react";
import { ExternalLink } from "@/components/animate-ui/icons/external-link";
import { AppCredentialsForm } from "./AppCredentialsForm";
import { CopyField } from "./CopyField";
import { SideKickLogo } from "@/components/SideKickLogo";
import { useSession } from "./session";
import { t } from "@/i18n";
import { secretStoreName } from "@/lib/platform";

const DEVELOPER_SETTINGS_URL = "https://kick.com/settings/developer";
const SCOPES = "user:read  channel:read  chat:write";

/**
 * First run. Kick's OAuth requires a client secret, which an app shipped to
 * many people can't keep, so each user connects their own (free) Kick app.
 */
export function SetupScreen() {
  const redirectUri = useSession((s) => s.redirectUri);
  return (
    <div className="h-full overflow-y-auto">
      <div className="mx-auto flex max-w-xl flex-col gap-6 px-6 py-12">
        <header className="flex flex-col gap-2">
          <SideKickLogo height={28} className="text-paper" />
          <h1 className="mt-3 font-display text-3xl font-semibold tracking-[-0.03em]">{t("Connect your Kick app")}</h1>
          <p className="text-[0.8125rem] text-mist">
            {t(
              "This app talks to Kick through a developer app that you own. It takes about two minutes and you only do it once. Your Client Secret is kept in {store}.",
              { store: secretStoreName() },
            )}
          </p>
        </header>

        <ol className="flex flex-col gap-6 rounded-xl border border-seam bg-graphite p-6">
          <Step n={1} title={t("Create an app on Kick")}>
            <p>{t("Open Kick's developer settings (two-factor authentication must be on) and create a new app. Any name works.")}</p>
            <button
              type="button"
              onClick={() => void openExternal(DEVELOPER_SETTINGS_URL)}
              className="inline-flex items-center gap-1.5 self-start text-xs font-medium text-signal underline decoration-signal-line underline-offset-4 hover:decoration-signal"
            >
              {t("Open kick.com/settings/developer")}
              <ExternalLink animateOnHover animateOnTap className="size-3" />
            </button>
          </Step>
          <Step n={2} title={t("Set the redirect URL and scopes")}>
            <p>{t("Paste this as the app's redirect URL:")}</p>
            <CopyField value={redirectUri} label={t("redirect URL")} />
            <p>
              {t("Enable these scopes:")} <span className="font-mono text-paper">{SCOPES}</span>
            </p>
          </Step>
          <Step n={3} title={t("Paste your app's credentials")}>
            <AppCredentialsForm submitLabel={t("Connect app")} />
          </Step>
        </ol>
      </div>
    </div>
  );
}

function Step({ n, title, children }: { n: number; title: string; children: ReactNode }) {
  return (
    <li className="flex gap-4">
      <span className="flex size-7 shrink-0 items-center justify-center rounded-full bg-signal font-mono text-xs font-semibold text-signal-ink">
        {n}
      </span>
      <div className="flex min-w-0 flex-1 flex-col gap-2 text-xs text-fog">
        <h2 className="text-[0.8125rem] font-semibold text-paper">{t(title)}</h2>
        {children}
      </div>
    </li>
  );
}
