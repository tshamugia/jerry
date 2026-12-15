import { useEffect, useMemo } from "react";
import { useCommandKeys } from "../commands/dispatch";
import { ShortcutTable } from "../commands/ShortcutTable";
import { ClipboardDialog } from "../features/clipboard/ClipboardDialog";
import { DeleteDialog } from "../features/delete/DeleteDialog";
import { DevPanel } from "../features/dev/DevPanel";
import { DropMenu } from "../features/drop/DropMenu";
import { PaneList } from "../features/file-list/PaneList";
import { HistoryDialog } from "../features/history/HistoryDialog";
import { OpenManyDialog } from "../features/navigation/OpenManyDialog";
import { ShellDialog } from "../features/navigation/ShellDialog";
import { PropertiesDialog } from "../features/properties/PropertiesDialog";
import { NewFileDialog } from "../features/rename/NewFileDialog";
import { RenameDialogs } from "../features/rename/RenameDialogs";
import { SearchDialog } from "../features/search/SearchDialog";
import { SelectByPattern } from "../features/selection/SelectByPattern";
import { ConflictDialog } from "../features/transfers/ConflictDialog";
import { StartDialog } from "../features/transfers/StartDialog";
import { TransferToDialog } from "../features/transfers/TransferToDialog";
import { UnfinishedNotice } from "../features/transfers/UnfinishedNotice";
import { UpdateNotice } from "../features/updates/UpdateNotice";
import { commands } from "../ipc";
import { useAppearance } from "../stores/appearance";
import { useSettings } from "../stores/settings";
import { useTabs } from "../stores/tabs";
import { Toasts } from "../ui/Toasts";
import { Frame } from "./Frame";

/**
 * The window. It renders once the settings, the Windows appearance and the panes' tabs (the
 * restored session) are in, so the first frame already has the right theme, density, accent,
 * zone sizes and tabs; then the core shows the window, which was created hidden (no flash).
 */
export function App() {
  const settings = useSettings((state) => state.settings);
  const appearance = useAppearance((state) => state.appearance);
  const tabs = useTabs(
    (state) => state.left.active !== undefined && state.right.active !== undefined,
  );
  const ready = settings !== undefined && appearance !== undefined && tabs;
  const dev = useMemo(() => (import.meta.env.DEV ? <DevPanel /> : undefined), []);
  const left = useMemo(() => <PaneList pane="left" />, []);
  const right = useMemo(() => <PaneList pane="right" />, []);

  useEffect(() => {
    if (ready) {
      void commands.appReady();
    }
  }, [ready]);
  useCommandKeys();

  if (!settings || !appearance || !tabs) {
    return null;
  }
  return (
    <>
      <Frame settings={settings} left={left} right={right} previewContent={dev} />
      <ShortcutTable />
      <SelectByPattern />
      <SearchDialog />
      <OpenManyDialog />
      <DeleteDialog />
      <TransferToDialog />
      <StartDialog />
      <PropertiesDialog />
      <ConflictDialog />
      <RenameDialogs />
      <NewFileDialog />
      <DropMenu />
      <HistoryDialog />
      <Toasts>
        <UnfinishedNotice />
        <UpdateNotice />
      </Toasts>
      <ClipboardDialog />
      <ShellDialog />
    </>
  );
}
