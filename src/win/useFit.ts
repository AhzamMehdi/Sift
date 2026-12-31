// Keeps a row of controls inside the window: when it doesn't fit, button labels give way to
// their icons, from the right, so the first (main) buttons keep theirs longest. Tabs lose
// their icons instead, all together, and go on to a second line only if that isn't enough.

import { useLayoutEffect } from "react";

const COMPACT = "data-compact";
const WRAP = "data-wrap";

/** `item` matches what can shrink; CSS hides the label or icon of items marked `data-compact`. */
export function useFit(row: HTMLElement | null, item: string, together = false) {
  useLayoutEffect(() => {
    if (!row) return;
    const fit = () => {
      row.removeAttribute(WRAP);
      const items = [...row.querySelectorAll<HTMLElement>(item)];
      for (const el of items) {
        el.removeAttribute(COMPACT);
        // Only ever set below: an icon alone needs its name in the tooltip.
        el.removeAttribute("title");
      }
      const full = () => row.scrollWidth <= row.clientWidth + 1;
      for (const el of items.reverse()) {
        if (full()) break;
        for (const x of together ? items : [el]) {
          x.setAttribute(COMPACT, "");
          if (!together) x.title = [x.getAttribute("aria-label"), x.parentElement?.title].filter(Boolean).join("\n");
        }
        if (together) break;
      }
      if (together && !full()) row.setAttribute(WRAP, "");
    };
    fit();
    const size = new ResizeObserver(fit);
    size.observe(row);
    // Not attributes: fit itself changes those.
    const content = new MutationObserver(fit);
    content.observe(row, { childList: true, subtree: true, characterData: true });
    // The interface font is wider than the one shown until it has loaded.
    void document.fonts.ready.then(fit);
    return () => {
      size.disconnect();
      content.disconnect();
    };
  }, [row, item, together]);
}
