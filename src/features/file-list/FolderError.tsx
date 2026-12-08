import type { ReactNode } from "react";
import { useStore } from "zustand";
import { commands, type JerryError } from "../../ipc";
import { useFolder } from "../../stores/folder";
import type { Tab } from "../../stores/tabs";
import { showToast } from "../../stores/toasts";
import { errorText, folderErrorText, type NextStep, nextSteps, strings } from "../../strings";

const t = strings.errors;

/**
 * Why the folder couldn't be shown, over the list, and what to do next (PRD «შეცდომები…»):
 * "You don't have permission to open this folder" with Show in Explorer (Explorer can ask Windows
 * for access) and Go back to the folder before; Retry always, since the folder can come back (a
 * drive plugged in, access given).
 */
export function FolderError({ tab, error }: { tab: Tab; error: JerryError }) {
  const listing = useFolder(tab.folder, (state) => state.listing);
  const canGoBack = useStore(tab.store, (state) => state.index > 0);
  const steps = nextSteps(error);
  const shown: NextStep[] = steps.includes("retry") ? steps : ["retry", ...steps];
  const button: Record<NextStep, ReactNode> = {
    showInExplorer: listing !== undefined && (
      <Step key="explorer" onClick={() => void showFolder(listing)}>
        {t.showInExplorer}
      </Step>
    ),
    retry: (
      <Step key="retry" onClick={() => void tab.folder.refresh()}>
        {t.retry}
      </Step>
    ),
    skip: canGoBack && (
      <Step key="back" onClick={() => tab.back()}>
        {t.goBack}
      </Step>
    ),
  };
  return (
    <>
      <p>{folderErrorText(error)}</p>
      <div className="pointer-events-auto flex flex-wrap justify-center gap-2">
        {shown.map((step) => button[step])}
      </div>
    </>
  );
}

function Step({ onClick, children }: { onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className="h-8 rounded-ctrl border border-ctrl-border bg-ctrl px-3 text-fg hover:bg-hover"
    >
      {children}
    </button>
  );
}

/** The folder of listing `listing`, selected in Explorer in the folder above it. */
async function showFolder(listing: number): Promise<void> {
  const result = await commands.listingShowInExplorer(listing);
  if (result.status === "error") {
    showToast({ title: t.cantShow, detail: errorText(result.error), tone: "error" });
  }
}
