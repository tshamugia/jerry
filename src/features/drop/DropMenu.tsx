import { useEffect, useRef } from "react";
import { strings } from "../../strings";
import { ContextMenu, MenuItem, MenuSeparator, openContextMenuAt } from "../../ui/ContextMenu";
import { answerDrop, useDropMenu } from "./drop";

const t = strings.drop.menu;

/**
 * Asks what to do with files dropped with the right button, where they were dropped (PRD): Copy
 * here, Move here, Cancel. What isn't possible there is gray.
 */
export function DropMenu() {
  const question = useDropMenu((state) => state.question);
  const trigger = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    if (question && trigger.current) {
      openContextMenuAt(trigger.current, question.x, question.y);
    }
  }, [question]);
  return (
    <ContextMenu
      label={t.label}
      onOpenChange={(open) => {
        if (!open) {
          answerDrop();
        }
      }}
      menu={
        <>
          <MenuItem disabled={!question?.offer.copy} onSelect={() => answerDrop("copy")}>
            {t.copy}
          </MenuItem>
          <MenuItem disabled={!question?.offer.move} onSelect={() => answerDrop("move")}>
            {t.move}
          </MenuItem>
          <MenuSeparator />
          <MenuItem onSelect={() => answerDrop()}>{t.cancel}</MenuItem>
        </>
      }
    >
      <span ref={trigger} className="hidden" />
    </ContextMenu>
  );
}
