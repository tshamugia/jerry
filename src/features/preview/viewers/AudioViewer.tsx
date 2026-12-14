import { AudioPlayer } from "./AudioPlayer";
import type { ViewerProps } from "./viewers";

/** MP3 and WAV. */
export default function AudioViewer(props: ViewerProps) {
  return <AudioPlayer {...props} />;
}
