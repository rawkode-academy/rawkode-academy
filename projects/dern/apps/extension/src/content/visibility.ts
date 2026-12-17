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

function parseAlpha(token: string | undefined): number | null {
  if (token === undefined) return 1;
  const trimmed = token.trim();
  if (trimmed === "none") return 0;
  const raw = trimmed.endsWith("%") ? Number.parseFloat(trimmed) / 100 : Number.parseFloat(trimmed);
  if (Number.isNaN(raw)) return null;
  return Math.min(1, Math.max(0, raw));
}

function parseComponent(token: string | undefined, unitScale: number, percentScale: number): number | null {
  if (token === undefined) return null;
  const trimmed = token.trim();
  if (trimmed === "none") return 0;
  const raw = trimmed.endsWith("%")
    ? (Number.parseFloat(trimmed) * percentScale) / 100
    : Number.parseFloat(trimmed) * unitScale;
  return Number.isNaN(raw) ? null : raw;
}

function parseAngleDegrees(token: string | undefined): number | null {
  if (token === undefined) return null;
  const trimmed = token.trim();
  if (trimmed === "none") return 0;
  const match = /^([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(deg|rad|grad|turn)?$/i.exec(trimmed);
  if (!match?.[1]) return null;
  const n = Number.parseFloat(match[1]);
  if (Number.isNaN(n)) return null;
  switch ((match[2] ?? "deg").toLowerCase()) {
    case "rad":
      return (n * 180) / Math.PI;
    case "grad":
      return n * 0.9;
    case "turn":
      return n * 360;
    default:
      return n;
  }
}

function linearToSrgb255(linear: number): number {
  const clamped = Math.min(1, Math.max(0, linear));
  const encoded =
    clamped <= 0.0031308 ? 12.92 * clamped : 1.055 * Math.pow(clamped, 1 / 2.4) - 0.055;
  return encoded * 255;
}

function oklabToSrgb(l: number, a: number, b: number, alpha: number): Colour {
  const l_ = l + 0.3963377774 * a + 0.2158037573 * b;
  const m_ = l - 0.1055613458 * a - 0.0638541728 * b;
  const s_ = l - 0.0894841775 * a - 1.2914855480 * b;
  const l3 = l_ * l_ * l_;
  const m3 = m_ * m_ * m_;
  const s3 = s_ * s_ * s_;
  const rLin = +4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3;
  const gLin = -1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3;
  const bLin = -0.0041960863 * l3 - 0.7034186147 * m3 + 1.7076147010 * s3;
  return {
    red: linearToSrgb255(rLin),
    green: linearToSrgb255(gLin),
    blue: linearToSrgb255(bLin),
    alpha
  };
}

/** Parses CSS hex, `transparent`, and CSS Color 3/4 functional colours. */
function parseColour(colour: string | undefined): Colour | null {
  if (!colour) return null;
  const value = colour.trim().toLowerCase();
  if (value === "transparent") return { red: 0, green: 0, blue: 0, alpha: 0 };
  if (value === "black") return { red: 0, green: 0, blue: 0, alpha: 1 };
  if (value === "white") return { red: 255, green: 255, blue: 255, alpha: 1 };

  const hex = /^#([0-9a-f]{3}|[0-9a-f]{4}|[0-9a-f]{6}|[0-9a-f]{8})$/.exec(value);
  if (hex?.[1]) {
    const h = hex[1];
    if (h.length === 3 || h.length === 4) {
      const r = Number.parseInt(h[0]! + h[0]!, 16);
      const g = Number.parseInt(h[1]! + h[1]!, 16);
      const b = Number.parseInt(h[2]! + h[2]!, 16);
      const alpha = h.length === 4 ? Number.parseInt(h[3]! + h[3]!, 16) / 255 : 1;
      return { red: r, green: g, blue: b, alpha };
    }
    const r = Number.parseInt(h.slice(0, 2), 16);
    const g = Number.parseInt(h.slice(2, 4), 16);
    const b = Number.parseInt(h.slice(4, 6), 16);
    const alpha = h.length === 8 ? Number.parseInt(h.slice(6, 8), 16) / 255 : 1;
    return { red: r, green: g, blue: b, alpha };
  }

  const functional = /^(rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\((.*)\)$/.exec(value);
  if (!functional?.[2]) return null;
  const fn = functional[1]!;
  const inner = functional[2].trim();
  const slashSplit = inner.split(/\s*\/\s*/);
  if (slashSplit.length > 2) return null;
  const channelPart = slashSplit[0]?.trim() ?? "";
  let tokens = channelPart.split(/\s*,\s*|\s+/).filter(Boolean);
  let alphaToken = slashSplit.length === 2 ? slashSplit[1] : undefined;
  if (slashSplit.length === 1 && (fn === "rgb" || fn === "rgba" || fn === "hsl" || fn === "hsla") && tokens.length === 4) {
    alphaToken = tokens[3];
    tokens = tokens.slice(0, 3);
  }
  const alpha = parseAlpha(alphaToken);
  if (alpha === null) return null;

  if (fn === "rgb" || fn === "rgba") {
    if (tokens.length !== 3) return null;
    const red = parseComponent(tokens[0], 1, 255);
    const green = parseComponent(tokens[1], 1, 255);
    const blue = parseComponent(tokens[2], 1, 255);
    if (red === null || green === null || blue === null) return null;
    return { red, green, blue, alpha };
  }

  if (fn === "hsl" || fn === "hsla" || fn === "hwb") {
    if (tokens.length !== 3) return null;
    if (parseAngleDegrees(tokens[0]) === null) return null;
    if (parseComponent(tokens[1], 1, 100) === null || parseComponent(tokens[2], 1, 100) === null) {
      return null;
    }
    return { red: Number.NaN, green: Number.NaN, blue: Number.NaN, alpha };
  }

  if (fn === "oklab") {
    if (tokens.length !== 3) return null;
    const l = parseComponent(tokens[0], 1, 1);
    const a = parseComponent(tokens[1], 1, 0.4);
    const b = parseComponent(tokens[2], 1, 0.4);
    if (l === null || a === null || b === null) return null;
    return oklabToSrgb(l, a, b, alpha);
  }

  if (fn === "oklch") {
    if (tokens.length !== 3) return null;
    const l = parseComponent(tokens[0], 1, 1);
    const c = parseComponent(tokens[1], 1, 0.4);
    const hDeg = parseAngleDegrees(tokens[2]);
    if (l === null || c === null || hDeg === null) return null;
    const hRad = (hDeg * Math.PI) / 180;
    return oklabToSrgb(l, c * Math.cos(hRad), c * Math.sin(hRad), alpha);
  }

  if (fn === "lab" || fn === "lch") {
    if (tokens.length !== 3) return null;
    if (
      parseComponent(tokens[0], 1, 100) === null ||
      parseComponent(tokens[1], 1, 125) === null ||
      (fn === "lch" ? parseAngleDegrees(tokens[2]) : parseComponent(tokens[2], 1, 125)) === null
    ) {
      return null;
    }
    return { red: Number.NaN, green: Number.NaN, blue: Number.NaN, alpha };
  }

  if (fn === "color") {
    if (tokens.length !== 4) return null;
    const space = tokens[0]!;
    const c1 = parseComponent(tokens[1], 1, 1);
    const c2 = parseComponent(tokens[2], 1, 1);
    const c3 = parseComponent(tokens[3], 1, 1);
    if (c1 === null || c2 === null || c3 === null) return null;
    if (space === "srgb") {
      return {
        red: Math.min(255, Math.max(0, c1 * 255)),
        green: Math.min(255, Math.max(0, c2 * 255)),
        blue: Math.min(255, Math.max(0, c3 * 255)),
        alpha
      };
    }
    if (space === "srgb-linear") {
      return {
        red: linearToSrgb255(c1),
        green: linearToSrgb255(c2),
        blue: linearToSrgb255(c3),
        alpha
      };
    }
    if (
      space === "display-p3" ||
      space === "a98-rgb" ||
      space === "prophoto-rgb" ||
      space === "rec2020" ||
      space === "xyz" ||
      space === "xyz-d50" ||
      space === "xyz-d65"
    ) {
      return { red: Number.NaN, green: Number.NaN, blue: Number.NaN, alpha };
    }
    return null;
  }

  return null;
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
  const rawColour = (style.getPropertyValue("-webkit-text-fill-color") || style.color || "").trim();
  const normalizedColour = rawColour.toLowerCase();
  if (
    normalizedColour &&
    normalizedColour !== "initial" &&
    normalizedColour !== "canvastext" &&
    normalizedColour !== "fieldtext"
  ) {
    const text = parseColour(normalizedColour);
    if (!text || text.alpha < MINIMUM_TEXT_ALPHA) return false;
    const background = backgroundBehind(el, view);
    if (background && !Number.isNaN(text.red) && !Number.isNaN(background.red)) {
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
