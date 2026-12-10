import { describe, expect, it } from "vitest";
import { JSDOM } from "jsdom";
import { isElementFillableAndVisible } from "../src/content/visibility.js";

function makeVisibleRect(
  el: Element,
  rect: { left: number; top: number; width: number; height: number }
): void {
  Object.defineProperty(el, "getBoundingClientRect", {
    configurable: true,
    value: () => ({
      left: rect.left,
      top: rect.top,
      right: rect.left + rect.width,
      bottom: rect.top + rect.height,
      width: rect.width,
      height: rect.height,
      x: rect.left,
      y: rect.top,
      toJSON: () => ({})
    })
  });
}

describe("Computed Visibility & Anti-Exfiltration Filtering", () => {
  it("accepts visible, connected, in-viewport inputs with non-zero bounding box", () => {
    const dom = new JSDOM(
      `<!doctype html><html><body><form><input id="u" type="text" /></form></body></html>`,
      { url: "https://github.com/login" }
    );
    const input = dom.window.document.getElementById("u")!;
    makeVisibleRect(input, { left: 40, top: 60, width: 220, height: 36 });
    expect(isElementFillableAndVisible(input, dom.window as unknown as Window)).toBe(true);
  });

  it("blocks display:none, visibility:hidden, opacity:0 on input or any ancestor", () => {
    const dom = new JSDOM(
      `<!doctype html><html><body>
        <div id="wrap-none" style="display: none"><input id="i-none" type="password" /></div>
        <div id="wrap-vis" style="visibility: hidden"><input id="i-vis" type="password" /></div>
        <div id="wrap-op" style="opacity: 0"><input id="i-op" type="password" /></div>
        <input id="i-self-op" type="text" style="opacity: 0" />
        <input id="i-collapse" type="text" style="visibility: collapse" />
      </body></html>`,
      { url: "https://github.com/login" }
    );
    for (const id of ["i-none", "i-vis", "i-op", "i-self-op", "i-collapse"]) {
      const el = dom.window.document.getElementById(id)!;
      makeVisibleRect(el, { left: 40, top: 60, width: 220, height: 36 });
      expect(isElementFillableAndVisible(el, dom.window as unknown as Window)).toBe(false);
    }
  });

  it("blocks zero-size, off-viewport, overflow-clipped, hidden, disabled, and readonly fields", () => {
    const dom = new JSDOM(
      `<!doctype html><html><body>
        <input id="i-zero" type="password" />
        <input id="i-offscreen" type="password" />
        <input id="i-hidden" type="hidden" />
        <input id="i-disabled" type="text" disabled />
        <input id="i-readonly" type="text" readonly />
        <input id="i-clip" type="text" style="clip-path: inset(50%)" />
        <div id="clip-parent" style="overflow: hidden"><input id="i-clipped-child" type="password" /></div>
      </body></html>`,
      { url: "https://github.com/login" }
    );
    const doc = dom.window.document;
    const win = dom.window as unknown as Window;

    makeVisibleRect(doc.getElementById("i-zero")!, { left: 20, top: 20, width: 0, height: 0 });
    makeVisibleRect(doc.getElementById("i-offscreen")!, {
      left: -9999,
      top: 20,
      width: 200,
      height: 30
    });
    makeVisibleRect(doc.getElementById("i-hidden")!, { left: 20, top: 20, width: 200, height: 30 });
    makeVisibleRect(doc.getElementById("i-disabled")!, { left: 20, top: 20, width: 200, height: 30 });
    makeVisibleRect(doc.getElementById("i-readonly")!, { left: 20, top: 20, width: 200, height: 30 });
    makeVisibleRect(doc.getElementById("i-clip")!, { left: 20, top: 20, width: 200, height: 30 });

    const clipParent = doc.getElementById("clip-parent")!;
    makeVisibleRect(clipParent, { left: 0, top: 0, width: 0, height: 0 });
    const clippedChild = doc.getElementById("i-clipped-child")!;
    makeVisibleRect(clippedChild, { left: 20, top: 20, width: 200, height: 30 });

    for (const id of [
      "i-zero",
      "i-offscreen",
      "i-hidden",
      "i-disabled",
      "i-readonly",
      "i-clip",
      "i-clipped-child"
    ]) {
      expect(isElementFillableAndVisible(doc.getElementById(id)!, win)).toBe(false);
    }
  });
});
