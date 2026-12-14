import { type ReactNode, useRef, useState } from "react";
import { whyFailed } from "./failure";
import { PLAYER, useMediaSource } from "./media";
import { Stage } from "./Stage";
import type { ViewerProps } from "./viewers";

/**
 * Plays sound: the file's cover (Windows gives an MP3's album art as its thumbnail) over
 * WebView2's player. `note` goes between them.
 */
export function AudioPlayer({
  url,
  name,
  stage,
  cover,
  note,
  onFail,
}: ViewerProps & { note?: ReactNode }) {
  const audio = useRef<HTMLAudioElement>(null);
  const [ready, setReady] = useState(false);
  useMediaSource(audio, url);
  return (
    <Stage
      className={stage}
      cover={cover}
      loading={!ready}
      note={
        <>
          {note}
          <audio
            ref={audio}
            {...PLAYER}
            aria-label={name}
            className="h-8 w-full shrink-0"
            onLoadedMetadata={() => setReady(true)}
            onError={() => void whyFailed(url).then(onFail)}
          />
        </>
      }
    />
  );
}
