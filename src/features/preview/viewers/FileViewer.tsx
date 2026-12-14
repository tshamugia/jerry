import { Component, type ReactNode, Suspense, useState } from "react";
import { strings } from "../../../strings";
import { Stage, ViewerControls } from "./Stage";
import type { FileDetails, Viewer, ViewFailure } from "./viewers";

const t = strings.preview.viewer;

/** Trying again can't help: the file itself is what it is. */
const FINAL: readonly ViewFailure[] = ["password", "tooLarge"];

/**
 * A file, shown by the viewer for its type (`viewerFor`): its thumbnail (`cover`) until the
 * viewer is ready, and again with the reason when the viewer can't show it. Without a viewer, or
 * until the core serves the file (`url`), the thumbnail alone, with `note` under it.
 *
 * It knows nothing of what it is in (the preview panel, Quick Look): `stage` sizes the box.
 */
export function FileViewer({
  viewer,
  url,
  name,
  stage,
  cover,
  note,
  onDetails,
}: {
  viewer: Viewer | undefined;
  url: string | undefined;
  name: string;
  stage: string;
  cover: ReactNode;
  note?: ReactNode;
  onDetails?: (details: FileDetails) => void;
}) {
  // By URL: another file starts over.
  const [failed, setFailed] = useState<{ url: string; why: ViewFailure }>();
  const [attempt, setAttempt] = useState(0);
  if (!viewer) {
    return <Stage className={stage} cover={cover} note={note} />;
  }
  if (failed && failed.url === url) {
    const retry = () => {
      setFailed(undefined);
      setAttempt(attempt + 1);
    };
    return (
      <Stage className={stage} cover={cover} note={<Failure why={failed.why} onRetry={retry} />} />
    );
  }
  const waiting = (
    <>
      <Stage className={stage} cover={cover} loading={url !== undefined} />
      {viewer.controls && <ViewerControls />}
    </>
  );
  if (url === undefined) {
    return waiting;
  }
  const fail = (why: ViewFailure) => setFailed({ url, why });
  return (
    <ViewerBoundary key={`${url}#${attempt}`} onError={() => fail("damaged")}>
      <Suspense fallback={waiting}>
        <viewer.Component
          url={url}
          name={name}
          stage={stage}
          cover={cover}
          onFail={fail}
          onDetails={onDetails}
        />
      </Suspense>
    </ViewerBoundary>
  );
}

/** Why the thumbnail stands in for the file, and a way to try again where that can help. */
function Failure({ why, onRetry }: { why: ViewFailure; onRetry: () => void }) {
  return (
    <p role="status" className="shrink-0 text-balance text-center text-fg-2 text-small">
      {t.failed[why]}
      {!FINAL.includes(why) && (
        <>
          {" "}
          <button
            type="button"
            className="rounded-ctrl text-accent-text hover:underline"
            onClick={onRetry}
          >
            {t.retry}
          </button>
        </>
      )}
    </p>
  );
}

/** A viewer that throws while it renders fails its file, not the window. */
class ViewerBoundary extends Component<
  { onError: () => void; children: ReactNode },
  { failed: boolean }
> {
  override state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  override componentDidCatch() {
    this.props.onError();
  }

  override render() {
    return this.state.failed ? null : this.props.children;
  }
}
