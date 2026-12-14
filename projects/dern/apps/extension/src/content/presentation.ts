/**
 * Clickjacking defences for Dern's in-page UI.
 *
 * Dern's icon, dropdown, save banner and passkey sheets live in closed shadow
 * roots, but their host elements sit in the page's document, where page CSS
 * and script can make them transparent, cover them, or move them. A trusted
 * click on an invisible Dern button is still a trusted click, so `isTrusted`
 * alone does not prove the user chose what Dern acts on.
 *
 * Each host is therefore locked (inline `!important` styles and, where the
 * browser supports it, the top layer), and a `PresentationGuard` only accepts
 * an activation when the host has been continuously presented, intact and
 * unobstructed, for `minimumVisibleMs` before the click, and the click itself
 * lands on the host. The continuous window matters: a page can restore the
 * host's styles from a capturing `pointerdown` listener, just before the click.
 */

/** Inline style every Dern host carries; a page change to it is tampering. */
export const LOCKED_HOST_STYLE = [
  "all: initial !important",
  "display: block !important",
  "position: fixed !important",
  "inset: 0px auto auto 0px !important",
  "width: 0px !important",
  "height: 0px !important",
  "margin: 0px !important",
  "padding: 0px !important",
  "border: 0px none !important",
  "background: transparent !important",
  "overflow: visible !important",
  "visibility: visible !important",
  "opacity: 1 !important",
  "filter: none !important",
  "transform: none !important",
  "clip-path: none !important",
  "mix-blend-mode: normal !important",
  "pointer-events: auto !important",
  "z-index: 2147483647 !important"
].join("; ");

/** How long a host must have been presented, unbroken, before a click counts. */
export const DEFAULT_MINIMUM_VISIBLE_MS = 500;
/** How often a shown host is checked while it waits for a click. */
export const DEFAULT_SAMPLE_INTERVAL_MS = 100;

const TOP_LAYER_SELECTORS = [":popover-open", "dialog:modal", ":fullscreen"];

/**
 * The hosts Dern created. A page can create its own `dern-ui-portal` element,
 * so a host is recognised by identity, never by its tag name.
 */
const dernHosts = new WeakSet<Element>();

/** True only for a host element that Dern itself created and locked. */
export function isDernHost(el: Element | null | undefined): boolean {
  return el !== null && el !== undefined && dernHosts.has(el);
}

/** Page elements currently in the top layer (they can paint over Dern's). */
function foreignTopLayerElements(doc: Document): Set<Element> {
  const found = new Set<Element>();
  for (const selector of TOP_LAYER_SELECTORS) {
    let matches: Element[] = [];
    try {
      matches = Array.from(doc.querySelectorAll(selector));
    } catch {
      continue;
    }
    for (const el of matches) {
      if (!isDernHost(el)) found.add(el);
    }
  }
  return found;
}

/** Applies the locked style to a host and, where supported, raises it into the top layer. */
export function lockHost(host: HTMLElement): void {
  dernHosts.add(host);
  host.setAttribute("style", LOCKED_HOST_STYLE);
  host.setAttribute("popover", "manual");
}

/** Moves a connected host to the top of the top layer. Returns false when unsupported. */
export function raiseHost(host: HTMLElement): boolean {
  const popover = host as HTMLElement & { showPopover?: () => void; hidePopover?: () => void };
  if (typeof popover.showPopover !== "function") return false;
  try {
    if (host.matches(":popover-open")) popover.hidePopover?.();
    popover.showPopover();
    return host.matches(":popover-open");
  } catch {
    return false;
  }
}

function parseOpacity(value: string): number {
  if (value === "") return 1;
  const parsed = Number.parseFloat(value);
  return Number.isNaN(parsed) ? 0 : parsed;
}

function isNone(value: string | undefined): boolean {
  return !value || value === "none";
}

/**
 * Where an activation happened. A pointer click carries its position; a click
 * made with the keyboard (Enter or Space on a focused button) or by assistive
 * technology has `detail === 0` and reports (0, 0), so the centre of the
 * activated element stands in for it. That element must still be the one
 * painted there, so a keyboard click on covered UI is refused as well.
 */
function activationPoint(event: Event): { x: number; y: number } {
  const pointer = event as Partial<MouseEvent>;
  const target = event.currentTarget as Partial<Element> | null;
  if (pointer.detail === 0 && typeof target?.getBoundingClientRect === "function") {
    const rect = target.getBoundingClientRect();
    return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
  }
  return {
    x: typeof pointer.clientX === "number" ? pointer.clientX : Number.NaN,
    y: typeof pointer.clientY === "number" ? pointer.clientY : Number.NaN
  };
}

export interface PresentationGuardOptions {
  now?: () => number;
  minimumVisibleMs?: number;
  sampleIntervalMs?: number;
}

export class PresentationGuard {
  private readonly doc: Document;
  private readonly win: Window;
  private readonly host: HTMLElement;
  private readonly probe: () => Element | null;
  private readonly now: () => number;
  private readonly minimumVisibleMs: number;
  private readonly sampleIntervalMs: number;
  private readonly expectedParent: Node | null;
  private inTopLayer = false;
  private foreignTopLayerBelow = new Set<Element>();
  private visibleSince: number | null = null;
  private timer: ReturnType<typeof setInterval> | null = null;

  /**
   * @param host A connected host that `lockHost` has locked.
   * @param probe The element whose centre is hit-tested between clicks.
   */
  constructor(
    doc: Document,
    win: Window,
    host: HTMLElement,
    probe: () => Element | null,
    options?: PresentationGuardOptions
  ) {
    this.doc = doc;
    this.win = win;
    this.host = host;
    this.probe = probe;
    this.now = options?.now ?? (() => Date.now());
    this.minimumVisibleMs = options?.minimumVisibleMs ?? DEFAULT_MINIMUM_VISIBLE_MS;
    this.sampleIntervalMs = options?.sampleIntervalMs ?? DEFAULT_SAMPLE_INTERVAL_MS;
    this.expectedParent = host.parentNode;
  }

  start(): void {
    this.raise();
    this.sample();
    this.timer = setInterval(() => this.sample(), this.sampleIntervalMs);
  }

  stop(): void {
    if (this.timer !== null) {
      clearInterval(this.timer);
      this.timer = null;
    }
    this.visibleSince = null;
  }

  private raise(): void {
    this.inTopLayer = raiseHost(this.host);
    this.foreignTopLayerBelow = foreignTopLayerElements(this.doc);
  }

  /** Records whether the host is presented now; any lapse restarts the clock. */
  sample(): void {
    // Forget page top-layer elements that have closed: if one reopens, it is
    // above Dern again.
    const current = foreignTopLayerElements(this.doc);
    for (const el of this.foreignTopLayerBelow) {
      if (!current.has(el)) this.foreignTopLayerBelow.delete(el);
    }
    if ([...current].some((el) => !this.foreignTopLayerBelow.has(el))) {
      this.visibleSince = null;
      this.raise();
      return;
    }

    const probe = this.probe();
    const rect = probe?.getBoundingClientRect();
    const presented =
      rect !== undefined &&
      rect.width > 0 &&
      rect.height > 0 &&
      this.isPresentedAt(rect.left + rect.width / 2, rect.top + rect.height / 2);
    if (!presented) {
      this.visibleSince = null;
    } else if (this.visibleSince === null) {
      this.visibleSince = this.now();
    }
  }

  /**
   * True when a click at the event's point may act: the host is presented and
   * hit at that point now, and has been presented without a break for the
   * minimum time. A failed check restarts the clock.
   */
  acceptsActivation(event: Event): boolean {
    const { x, y } = activationPoint(event);
    if (!this.isPresentedAt(x, y)) {
      this.visibleSince = null;
      return false;
    }
    return this.visibleSince !== null && this.now() - this.visibleSince >= this.minimumVisibleMs;
  }

  private isPresentedAt(x: number, y: number): boolean {
    const host = this.host;
    if (!host.isConnected || host.parentNode !== this.expectedParent) return false;
    if (host.getAttribute("style") !== LOCKED_HOST_STYLE) return false;
    if (host.hasAttribute("inert")) return false;
    if (this.inTopLayer) {
      try {
        if (!host.matches(":popover-open")) return false;
      } catch {
        return false;
      }
      const current = foreignTopLayerElements(this.doc);
      if ([...current].some((el) => !this.foreignTopLayerBelow.has(el))) return false;
    }

    let el: Element | null = host;
    while (el) {
      const style = this.win.getComputedStyle(el);
      if (style.display === "none") return false;
      // Top-layer content is painted apart from its ancestors, so their
      // opacity and filters only matter when the host is not in it.
      if (el === host || !this.inTopLayer) {
        if (parseOpacity(style.opacity) < 0.99) return false;
        if (!isNone(style.filter)) return false;
      }
      if (el === host) {
        if (style.visibility !== "visible") return false;
        if (!isNone(style.transform)) return false;
        if (!isNone((style as CSSStyleDeclaration & { clipPath?: string }).clipPath)) return false;
      }
      el = el.parentElement;
    }

    if (!Number.isFinite(x) || !Number.isFinite(y)) return false;
    const hitTest = (this.doc as Partial<Pick<Document, "elementFromPoint">>).elementFromPoint;
    if (typeof hitTest !== "function") return false;
    // The shadow root is closed, so a hit anywhere inside it reports the host.
    return hitTest.call(this.doc, x, y) === host;
  }
}
