import {
  type CSSProperties,
  lazy,
  type ReactNode,
  Suspense,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { useSinglePane } from "../features/navigation/panes";
import { Sidebar } from "../features/sidebar/Sidebar";
import { TransferPanel } from "../features/transfers/TransferPanel";
import type { Settings } from "../ipc";
import { setSetting } from "../stores/settings";
import { strings } from "../strings";
import { dragPreview, dragSidebar, dragSplit, frameColumns, layoutZones } from "./layout";
import { Pane } from "./Pane";
import { Splitter } from "./Splitter";
import { StatusBar } from "./StatusBar";
import { TitleBar } from "./TitleBar";

interface Props {
  settings: Settings;
  /** Each pane's content: its file list. */
  left?: ReactNode;
  right?: ReactNode;
  /** Dev builds: the dev panel, at the preview panel's foot. */
  previewContent?: ReactNode;
}

/** The preview panel loads on its own, after the first frame: it isn't on the start path. */
const PreviewPanel = lazy(() => import("../features/preview/PreviewPanel"));

/**
 * The window's zones, top to bottom: the 40 px title bar (each pane's tabs and the caption
 * buttons), the body (sidebar, two panes or one, preview), the transfer panel while a transfer
 * runs (`TransferPanel`), and the status bar. The sidebar, the pane divider and the preview
 * resize by drag; the sizes are saved in the settings. Ctrl+B hides the sidebar and Alt+P the
 * preview; in a narrow window the preview and then the sidebar hide too (`layout.ts`).
 */
export function Frame({ settings, left, right, previewContent }: Props) {
  const width = useWindowWidth();
  const sidebar = useDraggedSize("sidebarWidth", settings.sidebarWidth);
  const preview = useDraggedSize("previewWidth", settings.previewWidth);
  const split = useDraggedSize("paneSplit", settings.paneSplit);
  const zones = layoutZones(
    width,
    { sidebar: sidebar.value, preview: preview.value, split: split.value },
    settings.dualPane,
    settings.showSidebar,
    settings.showPreview,
  );
  const style = { "--frame-columns": frameColumns(zones) } as CSSProperties;
  useSinglePane(zones.dual);

  return (
    <div className="flex h-full flex-col bg-mica text-fg" style={style}>
      <TitleBar sidebar={zones.sidebar > 0} preview={zones.preview > 0} dual={zones.dual} />
      <div className="frame-columns grid min-h-0 flex-1">
        {zones.sidebar > 0 && <Sidebar />}
        <Pane
          side="left"
          edge={zones.sidebar > 0}
          handle={
            zones.sidebar > 0 && (
              <Splitter
                label={strings.frame.resizeSidebar}
                className="-left-1"
                onDrag={(x) => sidebar.drag(dragSidebar(x, width, zones))}
                onDrop={sidebar.drop}
              />
            )
          }
        >
          {left}
        </Pane>
        {zones.dual && (
          <>
            <div className="relative bg-stroke">
              <Splitter
                label={strings.frame.resizePanes}
                className="-left-1"
                onDrag={(x) => split.drag(dragSplit(x, width, zones))}
                onDrop={split.drop}
              />
            </div>
            <Pane side="right">{right}</Pane>
          </>
        )}
        {zones.preview > 0 && (
          <Preview content={previewContent}>
            <Splitter
              label={strings.frame.resizePreview}
              className="-left-1"
              onDrag={(x) => preview.drag(dragPreview(x, width, zones))}
              onDrop={preview.drop}
            />
          </Preview>
        )}
      </div>
      <TransferPanel />
      <StatusBar density={settings.density} dual={zones.dual} />
    </div>
  );
}

/**
 * The preview zone: its edge (`children`) and the panel (`features/preview`), which shows the
 * active pane's selected file. Until its code is in, the zone shows its header alone.
 */
function Preview({ children, content }: { children: ReactNode; content: ReactNode }) {
  return (
    <aside
      aria-label={strings.frame.preview}
      className="relative flex min-h-0 min-w-0 flex-col border-stroke border-l bg-bar"
    >
      {children}
      <Suspense
        fallback={
          <div className="flex h-11 shrink-0 items-center pr-2 pl-4 font-semibold text-fg-2 text-small">
            {strings.frame.preview}
          </div>
        }
      >
        <PreviewPanel extra={content} />
      </Suspense>
    </aside>
  );
}

type SizeKey = "sidebarWidth" | "previewWidth" | "paneSplit";

/**
 * A zone size the user can drag. While dragging, and until the saved value comes back from the
 * core (`settings:changed`), the dragged size shows; the drop saves it.
 */
function useDraggedSize(key: SizeKey, saved: number) {
  const [dragged, setDragged] = useState<number>();
  const latest = useRef<number | undefined>(undefined);

  // A saved value that arrives (this drop's, or another window's) replaces the dragged one.
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs when the saved value changes.
  useEffect(() => {
    latest.current = undefined;
    setDragged(undefined);
  }, [saved]);

  return {
    value: dragged ?? saved,
    drag(value: number) {
      latest.current = value;
      setDragged(value);
    },
    drop() {
      const value = latest.current;
      if (value === undefined || value === saved) {
        latest.current = undefined;
        setDragged(undefined);
        return;
      }
      void setSetting(key, value);
    },
  };
}

/** The window's width in CSS pixels, following resizes. */
function useWindowWidth(): number {
  return useSyncExternalStore(subscribeResize, () => window.innerWidth);
}

function subscribeResize(onResize: () => void): () => void {
  window.addEventListener("resize", onResize);
  return () => window.removeEventListener("resize", onResize);
}
