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
  let painted: (() => Element | null) | null = null;
  Object.defineProperty(doc, "elementFromPoint", {
    configurable: true,
    value: () => (painted ? painted() : null)
  });
  const ui = new ClosedShadowUi(doc, win, { requireTrustedEvent: false, requirePresentedUi: true });
  return {
    doc,
    win,
    anchor,
    ui,
    paint: (fn: () => Element | null) => {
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
    const { doc, anchor, ui, paint } = setup();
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
    const { doc, anchor, ui, paint } = setup();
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

  it("refuses clicks when the page makes an ancestor transparent or covers the UI", () => {
    const { doc, anchor, ui, paint } = setup();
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

    // The page fades the whole document.
    paint(() => host);
    doc.documentElement.style.opacity = "0.01";
    vi.advanceTimersByTime(2_000);
    item.click();
    expect(onSelectItem).not.toHaveBeenCalled();

    doc.documentElement.style.opacity = "";
    vi.advanceTimersByTime(2_000);
    item.click();
    expect(onSelectItem).toHaveBeenCalledTimes(1);
    ui.destroyAll();
  });

  it("guards Update Existing on the save banner the same way", () => {
    const { doc, ui, paint } = setup();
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
});
