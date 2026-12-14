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

/** Smallest alpha of the text colour of a control Dern will fill. */
export const MINIMUM_TEXT_ALPHA = 0.4;
/** Smallest font size, in CSS pixels, of a control Dern will fill. */
export const MINIMUM_FONT_SIZE_PX = 6;
/**
 * Text closer than this to its background on every RGB channel (0-255) is
 * taken as invisible: same-colour text on its own background.
 */
const INVISIBLE_TEXT_CHANNEL_DISTANCE = 24;
/** Points of a field probed for cover, and how many must show the field. */
const OCCLUSION_PROBES: ReadonlyArray<readonly [number, number]> = [
  [0.5, 0.5],
  [0.25, 0.25],
  [0.75, 0.25],
  [0.25, 0.75],
  [0.75, 0.75]
];
const MINIMUM_UNCOVERED_PROBES = 3;

interface Colour {
  red: number;
  green: number;
  blue: number;
  alpha: number;
}

/** Parses a computed `rgb()` / `rgba()` / `hsl()` / `hsla()` / `transparent` colour. */
function parseColour(colour: string | undefined): Colour | null {
  if (!colour) return null;
  const value = colour.trim().toLowerCase();
  if (value === "transparent") return { red: 0, green: 0, blue: 0, alpha: 0 };
  const functional = /^(rgba?|hsla?)\((.*)\)$/.exec(value);
  if (!functional?.[2]) return null;
  const parts = functional[2].split(/\s*[,/]\s*|\s+/).filter(Boolean);
  if (parts.length < 3) return null;
  const alphaText = parts[3];
  const alpha =
    alphaText === undefined
      ? 1
      : alphaText.endsWith("%")
        ? Number.parseFloat(alphaText) / 100
        : Number.parseFloat(alphaText);
  if (Number.isNaN(alpha)) return null;
  if (functional[1]!.startsWith("hsl")) {
    // Only the alpha of an hsl() colour is used.
    return { red: Number.NaN, green: Number.NaN, blue: Number.NaN, alpha };
  }
  const [red, green, blue] = parts.slice(0, 3).map((part) =>
    part.endsWith("%") ? (Number.parseFloat(part) * 255) / 100 : Number.parseFloat(part)
  ) as [number, number, number];
  return { red, green, blue, alpha };
}

/** The first opaque background colour behind `el`, if any. */
function backgroundBehind(el: Element, view: Window): Colour | null {
  let cur: Element | null = el;
  while (cur) {
    const background = parseColour(view.getComputedStyle(cur).backgroundColor);
    if (background && background.alpha >= 0.9) return background;
    if (background && background.alpha > 0) return null;
    cur = cur.parentElement;
  }
  return null;
}

function pixels(value: string | undefined): number | null {
  if (!value) return null;
  const match = /^(-?[\d.]+)px$/.exec(value.trim());
  if (!match?.[1]) return null;
  const parsed = Number.parseFloat(match[1]);
  return Number.isNaN(parsed) ? null : parsed;
}

/**
 * True when the text a control shows can be read: not faint, not the colour of
 * its background, not too small, and not pushed out of the box by text-indent.
 */
function showsReadableText(el: Element, style: CSSStyleDeclaration, view: Window, width: number): boolean {
  const text = parseColour(style.getPropertyValue("-webkit-text-fill-color") || style.color);
  if (text) {
    if (text.alpha < MINIMUM_TEXT_ALPHA) return false;
    const background = backgroundBehind(el, view);
    if (background && !Number.isNaN(text.red)) {
      const distance = Math.max(
        Math.abs(text.red - background.red),
        Math.abs(text.green - background.green),
        Math.abs(text.blue - background.blue)
      );
      if (distance < INVISIBLE_TEXT_CHANNEL_DISTANCE) return false;
    }
  }
  const fontSize = pixels(style.fontSize);
  if (fontSize !== null && fontSize < MINIMUM_FONT_SIZE_PX) return false;
  const indent = pixels(style.textIndent);
  if (indent !== null && Math.abs(indent) >= width) return false;
  return true;
}

/**
 * True when the element painted at (x, y) is the field itself or something
 * standing for it: the shadow host that contains it, or Dern's own icon. A
 * label or any other element painted there covers the field.
 */
function isFieldPaintedAt(el: Element, doc: Document, x: number, y: number): boolean {
  const hitTest = (doc as Partial<Pick<Document, "elementFromPoint">>).elementFromPoint;
  if (typeof hitTest !== "function") return true;
  const hit = hitTest.call(doc, x, y);
  if (!hit) return false;
  if (hit === el || el.contains(hit)) return true;
  // Dern's own icon may sit over the edge of the field. Only a host Dern made
  // counts: the page can create a `dern-ui-portal` element of its own.
  if (isDernHost(hit)) return true;
  // A field inside a web component's shadow root hit-tests as its host.
  let root = el.getRootNode();
  while (root && root !== doc && (root as ShadowRoot).host) {
    const host: Element = (root as ShadowRoot).host;
    if (host === hit) return true;
    root = host.getRootNode();
  }
  return false;
}

/**
 * True when most of several points spread over the field's visible area show
 * the field. One probe at the centre missed a cover with a hole there; a small
 * floating label or an eye button over part of the field still leaves most of
 * it showing. Skipped when the document has no hit testing (jsdom).
 */
function isMostlyUncovered(el: Element, doc: Document, visible: Box): boolean {
  let uncovered = 0;
  for (const [fractionX, fractionY] of OCCLUSION_PROBES) {
    const x = visible.left + (visible.right - visible.left) * fractionX;
    const y = visible.top + (visible.bottom - visible.top) * fractionY;
    if (isFieldPaintedAt(el, doc, x, y)) uncovered += 1;
  }
  return uncovered >= MINIMUM_UNCOVERED_PROBES;
}

interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

function intersection(a: Box, b: Box): Box {
  return {
    left: Math.max(a.left, b.left),
    top: Math.max(a.top, b.top),
    right: Math.min(a.right, b.right),
    bottom: Math.min(a.bottom, b.bottom)
  };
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
      if (!showsReadableText(el, style, view, el.getBoundingClientRect().width)) return false;
      const clipPath = (style as unknown as { clipPath?: string }).clipPath;
      if (clipPath && clipPath !== "none") return false;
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

  // The part of the field the user can see: inside the viewport and inside
  // every `overflow: hidden` / `overflow: clip` ancestor.
  let visible = intersection(rect, { left: 0, top: 0, right: vw, bottom: vh });
  if (!rectsIntersect(rect, { left: 0, top: 0, right: vw, bottom: vh })) {
    return false;
  }
  let parent: Element | null = el.parentElement;
  while (parent && parent !== doc.documentElement && parent !== doc.body) {
    const pStyle = view.getComputedStyle(parent);
    const ox = pStyle.overflowX || pStyle.overflow;
    const oy = pStyle.overflowY || pStyle.overflow;
    const clipsX = ox === "hidden" || ox === "clip" || ox === "auto" || ox === "scroll";
    const clipsY = oy === "hidden" || oy === "clip" || oy === "auto" || oy === "scroll";
    if (clipsX || clipsY) {
      const pRect = parent.getBoundingClientRect();
      if ((ox === "hidden" || ox === "clip" || oy === "hidden" || oy === "clip") &&
        (pRect.width <= 0 || pRect.height <= 0 || !rectsIntersect(rect, pRect))) {
        return false;
      }
      if (pRect.width > 0 && pRect.height > 0) {
        visible = intersection(visible, {
          left: clipsX ? pRect.left : visible.left,
          top: clipsY ? pRect.top : visible.top,
          right: clipsX ? pRect.right : visible.right,
          bottom: clipsY ? pRect.bottom : visible.bottom
        });
      }
    }
    parent = parent.parentElement;
  }
  if (visible.right <= visible.left || visible.bottom <= visible.top) {
    return false;
  }

  if (!isMostlyUncovered(el, doc, visible)) {
    return false;
  }

  return true;
}
