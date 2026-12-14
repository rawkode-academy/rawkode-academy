/**
 * Strict computed visibility and fillability checks run immediately before any
 * autofill or TOTP injection to prevent hidden-field exfiltration attacks.
 */

import { isDernHost } from "./presentation.js";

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

/**
 * Smallest width and height, in CSS pixels after transforms, of a control Dern
 * will fill. A 1x1 input or one shrunk with `transform: scale(0.01)` is not a
 * field the user can see.
 */
export const MINIMUM_FILLABLE_SIDE_PX = 8;

/**
 * Smallest opacity, multiplied down the ancestor chain, of a control Dern will
 * fill. An input at `opacity: 0.01` is as invisible as one at `opacity: 0`.
 */
export const MINIMUM_FILLABLE_OPACITY = 0.5;

/** True when a computed CSS colour is fully transparent. */
function isTransparentColour(colour: string | undefined): boolean {
  if (!colour) return false;
  const value = colour.trim().toLowerCase();
  if (value === "transparent") return true;
  const functional = /^(?:rgba?|hsla?)\((.*)\)$/.exec(value);
  if (!functional?.[1]) return false;
  const parts = functional[1].split(/\s*[,/]\s*|\s+/).filter(Boolean);
  if (parts.length < 4) return false;
  const alphaText = parts[3]!;
  const alpha = alphaText.endsWith("%")
    ? Number.parseFloat(alphaText) / 100
    : Number.parseFloat(alphaText);
  return !Number.isNaN(alpha) && alpha <= 0;
}

/**
 * True when the element painted at the centre of the field's visible area is
 * the field itself (or something standing for it, such as its label or the
 * shadow host that contains it). A field covered by another element is not one
 * the user can see. Skipped when the document has no hit testing (jsdom); every
 * browser the extension runs in has it.
 */
function isUnobstructedAt(el: Element, doc: Document, x: number, y: number): boolean {
  const hitTest = (doc as Partial<Pick<Document, "elementFromPoint">>).elementFromPoint;
  if (typeof hitTest !== "function") return true;
  const hit = hitTest.call(doc, x, y);
  if (!hit) return false;
  if (hit === el || el.contains(hit)) return true;
  // Dern's own icon may sit over the edge of the field. Only a host Dern made
  // counts: the page can create a `dern-ui-portal` element of its own.
  if (isDernHost(hit)) return true;
  if (hit.tagName.toUpperCase() === "LABEL" && (hit as HTMLLabelElement).control === el) return true;
  // A field inside a web component's shadow root hit-tests as its host.
  let root = el.getRootNode();
  while (root && root !== doc && (root as ShadowRoot).host) {
    const host: Element = (root as ShadowRoot).host;
    if (host === hit) return true;
    root = host.getRootNode();
  }
  return false;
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
 * 4. Noticeable: at least `MINIMUM_FILLABLE_SIDE_PX` on each side after transforms,
 *    at least `MINIMUM_FILLABLE_OPACITY` once ancestor opacities are multiplied,
 *    with text that is not transparent, and not covered by another element.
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

  let effectiveOpacity = 1;
  let cur: Element | null = el;
  while (cur) {
    const style = view.getComputedStyle(cur);
    if (style.display === "none") return false;
    if (style.visibility !== "visible") return false;
    const opacity = Number.parseFloat(style.opacity || "1");
    if (Number.isNaN(opacity) || opacity <= 0) return false;
    effectiveOpacity *= opacity;
    if (effectiveOpacity < MINIMUM_FILLABLE_OPACITY) return false;

    if (cur === el) {
      if (style.pointerEvents === "none") return false;
      const textFill = style.getPropertyValue("-webkit-text-fill-color");
      if (isTransparentColour(textFill || style.color)) return false;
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
  if (rect.width < MINIMUM_FILLABLE_SIDE_PX || rect.height < MINIMUM_FILLABLE_SIDE_PX) {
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

  const visibleLeft = Math.max(rect.left, 0);
  const visibleTop = Math.max(rect.top, 0);
  const visibleRight = Math.min(rect.right, vw);
  const visibleBottom = Math.min(rect.bottom, vh);
  if (!isUnobstructedAt(el, doc, (visibleLeft + visibleRight) / 2, (visibleTop + visibleBottom) / 2)) {
    return false;
  }

  return true;
}
