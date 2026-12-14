import { create } from "zustand";
import {
  commands,
  type DragDropped,
  type DragOver,
  type DropAction,
  type DropOffer,
  type DropPlace,
  events,
  subscribe,
} from "../../ipc";
import { showToast } from "../../stores/toasts";
import { errorText, strings } from "../../strings";
import { type DropSpot, spotAt } from "./spot";

/**
 * Files dropped on Jerry (PRD «Drag & Drop», #59), from other programs and from its own lists.
 * Windows runs the drag (OLE) and Jerry's core hears it; the page only says what is under the
 * cursor (`spotAt`) and lights it up while a drop there would do something. The core has the
 * files and the rules: what it answers is also what the cursor shows. A drop goes to the
 * transfer queue; dragged with the right button, it asks first (`DropMenu`).
 */

/** On the element a drop would go to; `styles.css` lights it up. */
const LIT = "data-drop-over";

/** The right button's menu: asked at `x`, `y` (CSS px), for the drop `session` on `place`. */
export interface DropQuestion {
  session: number;
  place: DropPlace;
  offer: DropOffer;
  x: number;
  y: number;
}

export const useDropMenu = create<{ question: DropQuestion | undefined }>(() => ({
  question: undefined,
}));

/** What the core was asked last: the place under the cursor, with the keys down. */
interface Asked {
  key: string;
  seq: number;
  items: number;
  spot: DropSpot | undefined;
  /** It answered that a drop there does something. */
  takes: boolean;
}

let asked: Asked | undefined;
let lit: Element | undefined;

/** Lights `element` up, and only it. Not through React: no row repaints as a drag passes over. */
function light(element: Element | undefined): void {
  if (element !== lit) {
    lit?.removeAttribute(LIT);
    element?.setAttribute(LIT, "");
    lit = element;
  }
}

/** Follows the drags over this window until the returned function is called. Call once. */
export function syncDrops(): () => void {
  const stops = [
    subscribe(events.dndOver, over),
    subscribe(events.dndLeave, () => end()),
    subscribe(events.dndDrop, (dropped) => void drop(dropped)),
  ];
  return () => {
    for (const stop of stops) {
      stop();
    }
    end();
    useDropMenu.setState({ question: undefined });
  };
}

function end(): void {
  asked = undefined;
  light(undefined);
}

/** The core's points are physical px. */
const cssPx = (px: number) => px / window.devicePixelRatio;

const target = (spot: DropSpot, items: number) => ({
  place: spot.place,
  name: spot.name,
  texts: strings.drop.texts(items),
});

/** The cursor moved or a key changed: asks the core only about another place, or other keys. */
function over({ session, seq, x, y, keys, items }: DragOver): void {
  const spot = spotAt(cssPx(x), cssPx(y));
  const key = JSON.stringify([session, keys, spot?.place]);
  if (asked?.key === key) {
    // The same place, maybe drawn anew meanwhile.
    asked.seq = seq;
    asked.spot = spot;
    light(asked.takes ? spot?.element : undefined);
    return;
  }
  const mine: Asked = { key, seq, items, spot, takes: false };
  asked = mine;
  if (spot?.element !== lit) {
    light(undefined);
  }
  void commands.dropTargetUpdate(session, seq, spot ? target(spot, items) : null).then((result) => {
    if (asked === mine) {
      mine.takes = result.status === "ok" && result.data.action !== null;
      light(mine.takes ? mine.spot?.element : undefined);
    }
  });
}

async function drop({ session, x, y, menu }: DragDropped): Promise<void> {
  const last = asked;
  end();
  const at = { x: cssPx(x), y: cssPx(y) };
  const spot = spotAt(at.x, at.y);
  if (!spot || !menu) {
    await finish(session, spot?.place ?? null, null);
    return;
  }
  // What the menu can offer; the place stays lit while it is open.
  light(spot.element);
  const offer = await commands.dropTargetUpdate(
    session,
    (last?.seq ?? 0) + 1,
    target(spot, last?.items ?? 1),
  );
  if (offer.status === "ok" && (offer.data.copy || offer.data.move)) {
    useDropMenu.setState({ question: { session, place: spot.place, offer: offer.data, ...at } });
  } else {
    light(undefined);
    await finish(session, null, null);
  }
}

/** The menu's answer; none for Cancel, Esc or a click elsewhere. Only the first one counts. */
export function answerDrop(action?: DropAction): void {
  const question = useDropMenu.getState().question;
  if (question) {
    useDropMenu.setState({ question: undefined });
    light(undefined);
    void finish(question.session, action ? question.place : null, action ?? null);
  }
}

/** Ends the drop: on `place`, as the keys said or with the menu's `action`; null lets it go. */
async function finish(
  session: number,
  place: DropPlace | null,
  action: DropAction | null,
): Promise<void> {
  const result = await commands.dropFinish(session, place, action);
  if (result.status === "error") {
    showToast({ title: strings.drop.failed, detail: errorText(result.error), tone: "error" });
  }
}
