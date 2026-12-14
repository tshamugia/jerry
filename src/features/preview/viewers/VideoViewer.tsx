import { useRef, useState } from "react";
import { strings } from "../../../strings";
import { AudioPlayer } from "./AudioPlayer";
import { whyFailed } from "./failure";
import { PLAYER, useMediaSource } from "./media";
import { Stage } from "./Stage";
import type { ViewerProps } from "./viewers";

/**
 * An MP4. One whose picture WebView2 has no decoder for (HEVC without Windows' extension) still
 * plays its sound, under its thumbnail, and says so.
 */
export default function VideoViewer(props: ViewerProps) {
  const [soundOnly, setSoundOnly] = useState(false);
  if (soundOnly) {
    const note = (
      <p className="shrink-0 text-balance text-center text-fg-2 text-small">
        {strings.preview.viewer.soundOnly}
      </p>
    );
    return <AudioPlayer {...props} note={note} />;
  }
  return <Player {...props} onSoundOnly={() => setSoundOnly(true)} />;
}

function Player({
  url,
  name,
  stage,
  cover,
  onFail,
  onDetails,
  onSoundOnly,
}: ViewerProps & { onSoundOnly: () => void }) {
  const video = useRef<HTMLVideoElement>(null);
  const [ready, setReady] = useState(false);
  useMediaSource(video, url);
  return (
    <Stage className={stage} cover={ready ? undefined : cover} loading={!ready}>
      <video
        ref={video}
        {...PLAYER}
        disablePictureInPicture
        aria-label={name}
        className={`size-full ${ready ? "" : "invisible"}`}
        onLoadedMetadata={(event) => {
          const { videoWidth, videoHeight } = event.currentTarget;
          if (videoWidth === 0) {
            onSoundOnly();
          } else {
            onDetails?.({ width: videoWidth, height: videoHeight });
          }
        }}
        onLoadedData={() => setReady(true)}
        onError={() => void whyFailed(url).then(onFail)}
      />
    </Stage>
  );
}
