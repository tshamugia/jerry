import { setSetting, useSettings } from "../../stores/settings";

/**
 * Shows or hides the preview panel (Alt+P); saved, so it stays so. Here, not with the panel:
 * the command registry is on the start path, the panel loads later (`PreviewPanel`).
 */
export function togglePreview(): void {
  const shown = useSettings.getState().settings?.showPreview;
  if (shown !== undefined) {
    void setSetting("showPreview", !shown);
  }
}
