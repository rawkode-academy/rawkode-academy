import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { JSDOM } from "jsdom";
import { ClosedShadowUi } from "../src/content/shadowUi.js";
import { LOCKED_HOST_STYLE } from "../src/content/presentation.js";
import type { PendingSavePreview } from "../src/shared/protocol.js";

function setRect(el: Element, left: number, top: number, width: number, height: number): void {
  Object.defineProperty(el, "getBoundingClientRect", {
    configurable: true,
    value: () => ({
      left,
      top,
      right: left + width,
      bottom: top + height,
      width,
      height,
      x: left,
      y: top,
      toJSON: () => ({})
    })
  });
}

function setup() {
  const dom = new JSDOM(
    `<!doctype html><html><body><input id="card" autocomplete="cc-number" /><div id="decoy"></div></body></html>`,
    { url: "https://shop.example/checkout" }
  );
  const doc = dom.window.document;
  const win = dom.window as unknown as Window;
  const anchor = doc.getElementById("card") as HTMLInputElement;
  setRect(anchor, 20, 40, 220, 36);
  // jsdom has no layout: report every Dern button and card as laid out, and
  // let each test choose what the browser would paint on top.
  const elementProto = dom.window.HTMLElement.prototype as unknown as { getBoundingClientRect: () => DOMRect };
  const originalRect = elementProto.getBoundingClientRect;
  elementProto.getBoundingClientRect = function (this: Element) {
    if (this.closest("dern-ui-portal") === null && this.getRootNode() !== doc) {
      return { left: 200, top: 40, right: 260, bottom: 80, width: 60, height: 40, x: 200, y: 40, toJSON: () => ({}) } as DOMRect;
    }
    return originalRect.call(this);
  };
  let painted: ((x: number, y: number) => Element | null) | null = null;
  Object.defineProperty(doc, "elementFromPoint", {
    configurable: true,
    value: (x: number, y: number) => (painted ? painted(x, y) : null)
  });
  const ui = new ClosedShadowUi(doc, win, { requireTrustedEvent: false, requirePresentedUi: true });
  return {
    doc,
    win,
    anchor,
    ui,
    paint: (fn: (x: number, y: number) => Element | null) => {
      painted = fn;
    }
  };
}

const preview: PendingSavePreview = {
  origin: "https://bank.example",
  url: "https://bank.example/login",
  username: "alice",
  existingMatch: { vault: "v1", itemId: "bank", name: "Bank", hasTotp: false, hasNotes: false, sectionCount: 0 },
  writableVaults: [{ vault: "v1", name: "Personal" }]
} as PendingSavePreview;

describe("Clickjacking defences for in-page Dern UI", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("locks each host's style and refuses clicks until the UI has been visible for a while", () => {
    const { doc, anchor, ui, paint } = setupWithTopLayer();
    const activated = vi.fn();
    ui.showFieldIcon(anchor, activated);
    const host = doc.querySelector("dern-ui-portal[data-dern-icon]") as HTMLElement;
    expect(host.getAttribute("style")).toBe(LOCKED_HOST_STYLE);
    paint(() => host);
    const button = ui._getInternalShadowsForTest().icon!.querySelector(".dern-icon-btn") as HTMLButtonElement;

    // Shown just now: a click that lands at once is refused.
    vi.advanceTimersByTime(100);
    button.click();
    expect(activated).not.toHaveBeenCalled();

    vi.advanceTimersByTime(600);
    button.click();
    expect(activated).toHaveBeenCalledTimes(1);
    ui.destroyAll();
  });

  it("ignores clicks while the host is transparent, and restarts the clock when it is restored", () => {
    const { doc, anchor, ui, paint } = setupWithTopLayer();
    const activated = vi.fn();
    ui.showFieldIcon(anchor, activated);
    const host = doc.querySelector("dern-ui-portal[data-dern-icon]") as HTMLElement;
    paint(() => host);
    const button = ui._getInternalShadowsForTest().icon!.querySelector(".dern-icon-btn") as HTMLButtonElement;
    vi.advanceTimersByTime(1_000);

    host.style.setProperty("opacity", "0", "important");
    vi.advanceTimersByTime(1_000);
    button.click();
    expect(activated).not.toHaveBeenCalled();

    // Restoring the styles just before the click (say, from a capturing
    // pointerdown listener) does not count as having been visible.
    host.setAttribute("style", LOCKED_HOST_STYLE);
    vi.advanceTimersByTime(100);
    button.click();
    expect(activated).not.toHaveBeenCalled();

    vi.advanceTimersByTime(600);
    button.click();
    expect(activated).toHaveBeenCalledTimes(1);
    ui.destroyAll();
  });

  it("refuses clicks while the page covers the UI", () => {
    const { doc, anchor, ui, paint } = setupWithTopLayer();
    const onSelectItem = vi.fn();
    ui.showDropdown({
      anchor,
      origin: "https://shop.example",
      locked: false,
      pairingRequired: false,
      idnWarning: null,
      matches: [{ vault: "v1", itemId: "visa", name: "Visa", kind: "#CreditCard", hasTotp: false, urls: [] }],
      showGenerator: false,
      callbacks: { onSelectItem }
    });
    const host = doc.querySelector("dern-ui-portal[data-dern-dropdown]") as HTMLElement;
    const item = ui._getInternalShadowsForTest().dropdown!.querySelector(".dern-item-btn") as HTMLButtonElement;

    // Something else is painted over the dropdown.
    paint(() => doc.getElementById("decoy"));
    vi.advanceTimersByTime(2_000);
    item.click();
    expect(onSelectItem).not.toHaveBeenCalled();

    // Uncovered (in the top layer, the page's own opacity does not reach it).
    paint(() => host);
    vi.advanceTimersByTime(2_000);
    item.click();
    expect(onSelectItem).toHaveBeenCalledTimes(1);
    ui.destroyAll();
  });

  it("guards Update Existing on the save banner the same way", () => {
    const { doc, ui, paint } = setupWithTopLayer();
    const onSave = vi.fn();
    ui.showSaveBanner({ preview, onSave, onDismiss: vi.fn() });
    const host = doc.querySelector("dern-ui-portal[data-dern-save-banner]") as HTMLElement;
    const update = Array.from(ui._getInternalShadowsForTest().banner!.querySelectorAll("button")).find(
      (b) => b.textContent === "Update Existing"
    ) as HTMLButtonElement;

    paint(() => host);
    host.style.setProperty("filter", "opacity(0)", "important");
    vi.advanceTimersByTime(2_000);
    update.click();
    expect(onSave).not.toHaveBeenCalled();

    host.setAttribute("style", LOCKED_HOST_STYLE);
    vi.advanceTimersByTime(2_000);
    update.click();
    expect(onSave).toHaveBeenCalledWith({ targetVault: "v1", mode: "update" });
    ui.destroyAll();
  });

  it("accepts a keyboard activation on the presented button, where the click carries no position", () => {
    const { doc, win, anchor, ui, paint } = setupWithTopLayer();
    const activated = vi.fn();
    ui.showFieldIcon(anchor, activated);
    const host = doc.querySelector("dern-ui-portal[data-dern-icon]") as HTMLElement;
    const button = ui._getInternalShadowsForTest().icon!.querySelector(".dern-icon-btn") as HTMLButtonElement;
    // The button is laid out at (200, 40)-(260, 80); only there is Dern painted.
    paint((x, y) => (x >= 200 && x <= 260 && y >= 40 && y <= 80 ? host : doc.body));
    vi.advanceTimersByTime(1_000);

    const MouseEventCtor = (win as unknown as { MouseEvent: typeof MouseEvent }).MouseEvent;
    // Enter or Space on a focused button: detail 0 and no pointer position.
    button.dispatchEvent(new MouseEventCtor("click", { bubbles: true, detail: 0, clientX: 0, clientY: 0 }));
    expect(activated).toHaveBeenCalledTimes(1);

    // A pointer click still has to land on Dern.
    vi.advanceTimersByTime(1_000);
    button.dispatchEvent(new MouseEventCtor("click", { bubbles: true, detail: 1, clientX: 5, clientY: 5 }));
    expect(activated).toHaveBeenCalledTimes(1);
    ui.destroyAll();
  });

  it("refuses a keyboard activation when the focused button is covered", () => {
    const { doc, win, anchor, ui, paint } = setupWithTopLayer();
    const activated = vi.fn();
    ui.showFieldIcon(anchor, activated);
    const button = ui._getInternalShadowsForTest().icon!.querySelector(".dern-icon-btn") as HTMLButtonElement;
    paint(() => doc.getElementById("decoy"));
    vi.advanceTimersByTime(1_000);
    const MouseEventCtor = (win as unknown as { MouseEvent: typeof MouseEvent }).MouseEvent;
    button.dispatchEvent(new MouseEventCtor("click", { bubbles: true, detail: 0 }));
    expect(activated).not.toHaveBeenCalled();
    ui.destroyAll();
  });

  it("treats a page-made dern-ui-portal in the top layer as foreign", () => {
    const { doc, anchor, ui, paint, topLayer } = setupWithTopLayer();
    const activated = vi.fn();
    ui.showFieldIcon(anchor, activated);
    const host = doc.querySelector("dern-ui-portal[data-dern-icon]") as HTMLElement;
    const button = ui._getInternalShadowsForTest().icon!.querySelector(".dern-icon-btn") as HTMLButtonElement;
    paint(() => host);
    vi.advanceTimersByTime(1_000);

    // The page opens its own "dern-ui-portal" popover above Dern's. With
    // pointer-events: none it is skipped by hit testing, so Dern's host is
    // still what elementFromPoint reports, but the decoy paints over it.
    const decoy = doc.createElement("dern-ui-portal");
    decoy.setAttribute("popover", "manual");
    decoy.setAttribute("style", "pointer-events: none");
    doc.body.appendChild(decoy);
    topLayer.show(decoy);
    vi.advanceTimersByTime(50);
    button.click();
    expect(activated).not.toHaveBeenCalled();
    ui.destroyAll();
  });

  it("notices a page popover that was below Dern being shown again above it", () => {
    const { doc, anchor, ui, paint, topLayer } = setupWithTopLayer();
    // The page opens a pointer-events: none popover before Dern shows its UI.
    const early = doc.createElement("div");
    early.setAttribute("popover", "manual");
    doc.body.appendChild(early);
    topLayer.show(early);

    const activated = vi.fn();
    ui.showFieldIcon(anchor, activated);
    const host = doc.querySelector("dern-ui-portal[data-dern-icon]") as HTMLElement;
    const button = ui._getInternalShadowsForTest().icon!.querySelector(".dern-icon-btn") as HTMLButtonElement;
    paint(() => host);
    vi.advanceTimersByTime(1_000);
    expect(topLayer.elements.at(-1)).toBe(host);

    // Hide and show it again in one task: the set of open elements is the
    // same, but it now paints over Dern.
    (early as HTMLElement & { hidePopover: () => void }).hidePopover();
    (early as HTMLElement & { showPopover: () => void }).showPopover();
    expect(topLayer.elements.at(-1)).toBe(early);
    button.click();
    expect(activated).not.toHaveBeenCalled();

    // Dern raises itself above it again and, after a fresh wait, accepts.
    vi.advanceTimersByTime(150);
    expect(topLayer.elements.at(-1)).toBe(host);
    button.click();
    expect(activated).not.toHaveBeenCalled();
    vi.advanceTimersByTime(600);
    button.click();
    expect(activated).toHaveBeenCalledTimes(1);
    ui.destroyAll();
  });

  it("finds page popovers opened inside open and closed shadow roots", () => {
    const { doc, anchor, ui, paint, topLayer } = setupWithTopLayer();
    const openHost = doc.createElement("div");
    doc.body.appendChild(openHost);
    const openRoot = openHost.attachShadow({ mode: "open" });
    const inOpenRoot = doc.createElement("div");
    openRoot.appendChild(inOpenRoot);

    const closedHost = doc.createElement("div");
    doc.body.appendChild(closedHost);
    const closedRoot = closedHost.attachShadow({ mode: "closed" });
    // Firefox lets content scripts read closed roots through this property.
    Object.defineProperty(closedHost, "openOrClosedShadowRoot", { value: closedRoot });
    const inClosedRoot = doc.createElement("div");
    closedRoot.appendChild(inClosedRoot);

    const activated = vi.fn();
    ui.showFieldIcon(anchor, activated);
    const host = doc.querySelector("dern-ui-portal[data-dern-icon]") as HTMLElement;
    const button = ui._getInternalShadowsForTest().icon!.querySelector(".dern-icon-btn") as HTMLButtonElement;
    paint(() => host);
    vi.advanceTimersByTime(1_000);

    for (const popover of [inOpenRoot, inClosedRoot]) {
      // Shown without an event the document can see.
      topLayer.elements.push(popover);
      button.click();
      expect(activated).not.toHaveBeenCalled();
      vi.advanceTimersByTime(1_000);
      expect(topLayer.elements.at(-1)).toBe(host);
    }
    button.click();
    expect(activated).toHaveBeenCalledTimes(1);
    ui.destroyAll();
  });

  it("also requires the browser's own visibility report, where the browser gives one", () => {
    const { doc, win, anchor, ui, paint } = setupWithTopLayer();
    // Stand in for Chromium's IntersectionObserver v2.
    const observers: Array<{ report: (isVisible: boolean) => void; observed: Element[] }> = [];
    class FakeIntersectionObserver {
      observed: Element[] = [];
      constructor(callback: (entries: Array<{ isVisible: boolean }>) => void, options: { trackVisibility?: boolean }) {
        expect(options.trackVisibility).toBe(true);
        observers.push({ report: (isVisible) => callback([{ isVisible }]), observed: this.observed });
      }
      observe(el: Element) {
        this.observed.push(el);
      }
      disconnect() {}
    }
    class FakeIntersectionObserverEntry {}
    Object.defineProperty(FakeIntersectionObserverEntry.prototype, "isVisible", { value: false });
    Object.assign(win, {
      IntersectionObserver: FakeIntersectionObserver,
      IntersectionObserverEntry: FakeIntersectionObserverEntry
    });

    const activated = vi.fn();
    ui.showFieldIcon(anchor, activated);
    const host = doc.querySelector("dern-ui-portal[data-dern-icon]") as HTMLElement;
    const button = ui._getInternalShadowsForTest().icon!.querySelector(".dern-icon-btn") as HTMLButtonElement;
    paint(() => host);
    expect(observers).toHaveLength(1);
    expect(observers[0]!.observed).toEqual([button]);

    // Everything the frame can see looks fine, but the browser says the UI is
    // not visible (an embedder made the frame transparent, say).
    observers[0]!.report(false);
    vi.advanceTimersByTime(1_000);
    button.click();
    expect(activated).not.toHaveBeenCalled();

    observers[0]!.report(true);
    vi.advanceTimersByTime(100);
    button.click();
    expect(activated).not.toHaveBeenCalled();
    vi.advanceTimersByTime(500);
    button.click();
    expect(activated).toHaveBeenCalledTimes(1);

    observers[0]!.report(false);
    button.click();
    expect(activated).toHaveBeenCalledTimes(1);
    ui.destroyAll();
  });

  it("shows the fill confirmation page in a locked host and reports whether it was presented", () => {
    const { doc, ui, paint } = setupWithTopLayer();
    ui.showFillConfirmation({ token: "t1", url: "chrome-extension://dern/fillConfirm.html#t1" });
    const host = doc.querySelector("dern-ui-portal[data-dern-fill-confirmation]") as HTMLElement;
    expect(host.getAttribute("style")).toBe(LOCKED_HOST_STYLE);
    const frame = ui._getInternalShadowsForTest().confirmation!.querySelector("iframe")!;
    expect(frame.getAttribute("src")).toBe("chrome-extension://dern/fillConfirm.html#t1");

    paint(() => host);
    vi.advanceTimersByTime(100);
    expect(ui.isFillConfirmationPresented("t1")).toBe(false);
    vi.advanceTimersByTime(600);
    expect(ui.isFillConfirmationPresented("t1")).toBe(true);
    expect(ui.isFillConfirmationPresented("another-token")).toBe(false);

    // Covered: refused, and the clock starts again.
    paint(() => doc.getElementById("decoy"));
    expect(ui.isFillConfirmationPresented("t1")).toBe(false);
    paint(() => host);
    expect(ui.isFillConfirmationPresented("t1")).toBe(false);

    ui.hideFillConfirmation("another-token");
    expect(doc.querySelector("dern-ui-portal[data-dern-fill-confirmation]")).not.toBeNull();
    ui.hideFillConfirmation("t1");
    expect(doc.querySelector("dern-ui-portal[data-dern-fill-confirmation]")).toBeNull();
    expect(ui.isFillConfirmationPresented("t1")).toBe(false);
  });

  it("refuses every click when Dern could not raise its UI into the top layer", () => {
    const { doc, anchor, ui, paint } = setup();
    const activated = vi.fn();
    ui.showFieldIcon(anchor, activated);
    const host = doc.querySelector("dern-ui-portal[data-dern-icon]") as HTMLElement;
    const button = ui._getInternalShadowsForTest().icon!.querySelector(".dern-icon-btn") as HTMLButtonElement;
    paint(() => host);
    vi.advanceTimersByTime(2_000);
    button.click();
    expect(activated).not.toHaveBeenCalled();
    ui.destroyAll();
  });
});

/**
 * jsdom has no top layer. This stands one in: `showPopover` puts an element on
 * top, `hidePopover` takes it out, both fire `beforetoggle` as browsers do, and
 * `:popover-open` matches what is in it.
 */
function setupWithTopLayer() {
  const base = setup();
  installTopLayer(base.win);
  return { ...base, topLayer: topLayers.get(base.win)! };
}

const topLayers = new WeakMap<Window, { show: (el: Element) => void; hide: (el: Element) => void; elements: Element[] }>();

function installTopLayer(win: Window) {
  const layer: Element[] = [];
  const EventCtor = (win as unknown as { Event: typeof Event }).Event;
  const elementProto = (win as unknown as { HTMLElement: typeof HTMLElement }).HTMLElement.prototype as HTMLElement & {
    showPopover: () => void;
    hidePopover: () => void;
  };
  const show = (el: Element) => {
    el.dispatchEvent(new EventCtor("beforetoggle"));
    const at = layer.indexOf(el);
    if (at >= 0) layer.splice(at, 1);
    layer.push(el);
  };
  const hide = (el: Element) => {
    const at = layer.indexOf(el);
    if (at < 0) return;
    el.dispatchEvent(new EventCtor("beforetoggle"));
    layer.splice(at, 1);
  };
  elementProto.showPopover = function (this: Element) {
    show(this);
  };
  elementProto.hidePopover = function (this: Element) {
    hide(this);
  };
  const originalMatches = (win as unknown as { Element: typeof Element }).Element.prototype.matches;
  (win as unknown as { Element: typeof Element }).Element.prototype.matches = function (this: Element, selector: string) {
    if (selector === ":popover-open") return layer.includes(this);
    return originalMatches.call(this, selector);
  };
  const querySelectorAllFor = (root: Document | ShadowRoot | Element, original: (s: string) => NodeListOf<Element>) =>
    function (selector: string): NodeListOf<Element> {
      if (selector === ":popover-open") {
        return layer.filter((el) => el.getRootNode() === (root instanceof (win as unknown as { Element: typeof Element }).Element ? root.getRootNode() : root)) as unknown as NodeListOf<Element>;
      }
      if (selector === "dialog:modal" || selector === ":fullscreen") return [] as unknown as NodeListOf<Element>;
      return original.call(root, selector);
    };
  const docProto = (win as unknown as { Document: typeof Document }).Document.prototype;
  const originalDocQuery = docProto.querySelectorAll;
  docProto.querySelectorAll = function (this: Document, selector: string) {
    return querySelectorAllFor(this, originalDocQuery as never)(selector);
  } as never;
  const shadowProto = (win as unknown as { ShadowRoot: typeof ShadowRoot }).ShadowRoot.prototype;
  const originalShadowQuery = shadowProto.querySelectorAll;
  shadowProto.querySelectorAll = function (this: ShadowRoot, selector: string) {
    return querySelectorAllFor(this, originalShadowQuery as never)(selector);
  } as never;
  topLayers.set(win, { show, hide, elements: layer });
}
