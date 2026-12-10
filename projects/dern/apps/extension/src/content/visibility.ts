/**
 * Strict computed visibility and fillability checks run immediately before any
 * autofill or TOTP injection to prevent hidden-field exfiltration attacks.
 */

export type FillableElement = HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement;

export function isFillableControl(el: Element | null | undefined): el is FillableElement {
  if (!el) return false;
  const tag = el.tagName?.toUpperCase();
  if (tag !== "INPUT" && tag !== "SELECT" && tag !== "TEXTAREA") {
    return false;
  }
  const ctrl = el as FillableElement;
  if ((ctrl as HTMLInputElement).disabled || (ctrl as HTMLInputElement).readOnly) {
    return false;
  }
  if (tag === "INPUT" && (ctrl as HTMLInputElement).type?.toLowerCase() === "hidden") {
    return false;
  }
  return true;
}

function rectsIntersect(
  a: { left: number; top: number; right: number; bottom: number },
  b: { left: number; top: number; right: number; bottom: number }
): boolean {
  const interLeft = Math.max(a.left, b.left);
  const interTop = Math.max(a.top, b.top);
  const interRight = Math.min(a.right, b.right);
  const interBottom = Math.min(a.bottom, b.bottom);
  return interRight > interLeft && interBottom > interTop;
}

/**
 * Verifies that `el` is:
 * 1. Connected to a visible document and not `disabled`, `readOnly`, or `type="hidden"`.
 * 2. Visible across itself and its entire ancestor chain (`display !== 'none'`,
 *    `visibility === 'visible'`, `opacity > 0`, not `pointer-events: none` on target,
 *    not CSS `clip-path: inset(50%)` or zero `clip: rect(0...)`).
 * 3. Non-zero bounding box and intersecting the active viewport (`innerWidth` x `innerHeight`)
 *    as well as any `overflow: hidden` / `clip` ancestor bounds.
 */
export function isElementFillableAndVisible(el: Element | null | undefined, win?: Window): boolean {
  if (!isFillableControl(el)) return false;
  if (!el.isConnected) return false;

  const doc = el.ownerDocument;
  const view = win ?? doc?.defaultView ?? (typeof window !== "undefined" ? window : undefined);
  if (!doc || !view) return false;

  if (doc.visibilityState === "hidden") {
    return false;
  }

  let cur: Element | null = el;
  while (cur) {
    const style = view.getComputedStyle(cur);
    if (style.display === "none") return false;
    if (style.visibility !== "visible") return false;
    const opacity = Number.parseFloat(style.opacity || "1");
    if (Number.isNaN(opacity) || opacity <= 0) return false;

    if (cur === el) {
      if (style.pointerEvents === "none") return false;
      const clipPath = (style as unknown as { clipPath?: string }).clipPath;
      if (clipPath && /^inset\(\s*50%/i.test(clipPath)) return false;
      if (style.clip && /^rect\(\s*0(px)?\s*,\s*0(px)?\s*,\s*0(px)?\s*,\s*0(px)?\s*\)$/i.test(style.clip)) {
        return false;
      }
    }

    if (cur.hasAttribute("hidden") || cur.hasAttribute("inert")) {
      return false;
    }

    cur = cur.parentElement;
  }

  const rect = el.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) {
    return false;
  }

  const vw = view.innerWidth || doc.documentElement?.clientWidth || 0;
  const vh = view.innerHeight || doc.documentElement?.clientHeight || 0;
  if (vw <= 0 || vh <= 0) return false;

  const inViewport = rectsIntersect(rect, { left: 0, top: 0, right: vw, bottom: vh });
  if (!inViewport) {
    return false;
  }

  // Ensure no `overflow: hidden` / `overflow: clip` ancestor collapses the visible region to zero
  let parent: Element | null = el.parentElement;
  while (parent && parent !== doc.documentElement && parent !== doc.body) {
    const pStyle = view.getComputedStyle(parent);
    const ox = pStyle.overflowX || pStyle.overflow;
    const oy = pStyle.overflowY || pStyle.overflow;
    if (ox === "hidden" || ox === "clip" || oy === "hidden" || oy === "clip") {
      const pRect = parent.getBoundingClientRect();
      if (pRect.width <= 0 || pRect.height <= 0 || !rectsIntersect(rect, pRect)) {
        return false;
      }
    }
    parent = parent.parentElement;
  }

  return true;
}
