import { describe, expect, it } from "vitest";
import { JSDOM } from "jsdom";
import { lockHost } from "../src/content/presentation.js";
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

  it("blocks near-invisible fields: faint, tiny, transformed or with transparent text", () => {
    const dom = new JSDOM(
      `<!doctype html><html><body>
        <input id="i-faint" type="tel" style="opacity: 0.01" />
        <div style="opacity: 0.6"><div style="opacity: 0.6"><input id="i-faint-ancestors" type="tel" /></div></div>
        <input id="i-tiny" type="tel" />
        <input id="i-scaled" type="tel" style="transform: scale(0.01)" />
        <input id="i-clear-text" type="tel" style="color: transparent" />
        <input id="i-clear-rgba" type="tel" style="color: rgba(0, 0, 0, 0)" />
        <input id="i-ok-faded" type="tel" style="opacity: 0.8" />
      </body></html>`,
      { url: "https://shop.example/checkout" }
    );
    const doc = dom.window.document;
    const win = dom.window as unknown as Window;
    for (const id of ["i-faint", "i-faint-ancestors", "i-clear-text", "i-clear-rgba", "i-ok-faded"]) {
      makeVisibleRect(doc.getElementById(id)!, { left: 20, top: 20, width: 200, height: 30 });
    }
    makeVisibleRect(doc.getElementById("i-tiny")!, { left: 20, top: 20, width: 1, height: 1 });
    // getBoundingClientRect reports the box after transforms.
    makeVisibleRect(doc.getElementById("i-scaled")!, { left: 20, top: 20, width: 2, height: 0.3 });

    for (const id of ["i-faint", "i-faint-ancestors", "i-tiny", "i-scaled", "i-clear-text", "i-clear-rgba"]) {
      expect(isElementFillableAndVisible(doc.getElementById(id)!, win), id).toBe(false);
    }
    expect(isElementFillableAndVisible(doc.getElementById("i-ok-faded")!, win)).toBe(true);
  });

  it("blocks fields covered by another element, even by their own label, and accepts Dern's icon", () => {
    const dom = new JSDOM(
      `<!doctype html><html><body>
        <label id="phone-label" for="phone">Phone</label>
        <input id="phone" type="tel" />
        <div id="cover"></div>
        <dern-ui-portal id="dern"></dern-ui-portal>
        <dern-ui-portal id="spoofed-dern"></dern-ui-portal>
      </body></html>`,
      { url: "https://shop.example/checkout" }
    );
    const doc = dom.window.document;
    const win = dom.window as unknown as Window;
    const phone = doc.getElementById("phone")!;
    makeVisibleRect(phone, { left: 20, top: 20, width: 200, height: 30 });

    let painted: Element | null = phone;
    const probes: Array<[number, number]> = [];
    Object.defineProperty(doc, "elementFromPoint", {
      configurable: true,
      value: (x: number, y: number) => {
        probes.push([x, y]);
        return painted;
      }
    });

    expect(isElementFillableAndVisible(phone, win)).toBe(true);
    // The centre and four points spread over the field are probed.
    expect(probes).toEqual([
      [120, 35],
      [70, 27.5],
      [170, 27.5],
      [70, 42.5],
      [170, 42.5]
    ]);

    painted = doc.getElementById("cover");
    expect(isElementFillableAndVisible(phone, win)).toBe(false);

    painted = null;
    expect(isElementFillableAndVisible(phone, win)).toBe(false);

    // An opaque label laid over the whole field hides it like any cover.
    painted = doc.getElementById("phone-label");
    expect(isElementFillableAndVisible(phone, win)).toBe(false);

    lockHost(doc.getElementById("dern")!);
    painted = doc.getElementById("dern");
    expect(isElementFillableAndVisible(phone, win)).toBe(true);

    // A `dern-ui-portal` the page made itself is just another cover.
    painted = doc.getElementById("spoofed-dern");
    expect(isElementFillableAndVisible(phone, win)).toBe(false);
  });

  it("blocks a cover with a hole over the centre and accepts a floating label over part of the field", () => {
    const dom = new JSDOM(
      `<!doctype html><html><body>
        <span id="floating-label">Email</span>
        <input id="email" type="email" />
        <div id="cover"></div>
      </body></html>`,
      { url: "https://shop.example/checkout" }
    );
    const doc = dom.window.document;
    const win = dom.window as unknown as Window;
    const email = doc.getElementById("email")!;
    makeVisibleRect(email, { left: 0, top: 0, width: 200, height: 40 });
    let paint: (x: number, y: number) => Element | null = () => email;
    Object.defineProperty(doc, "elementFromPoint", {
      configurable: true,
      value: (x: number, y: number) => paint(x, y)
    });

    // An opaque cover with a hole only where the centre probe lands.
    paint = (x, y) => (Math.abs(x - 100) < 5 && Math.abs(y - 20) < 5 ? email : doc.getElementById("cover"));
    expect(isElementFillableAndVisible(email, win)).toBe(false);

    // A long floating label, one line of text across the middle of the field
    // (centre included), without pointer-events: none.
    paint = (x, y) => (x >= 12 && x <= 180 && y >= 12 && y <= 28 ? doc.getElementById("floating-label") : email);
    expect(isElementFillableAndVisible(email, win)).toBe(true);
  });

  it("probes only the part of the field inside a scrolled container", () => {
    const dom = new JSDOM(
      `<!doctype html><html><body>
        <div id="scroller" style="overflow: auto"><input id="name" type="text" /></div>
      </body></html>`,
      { url: "https://shop.example/checkout" }
    );
    const doc = dom.window.document;
    const win = dom.window as unknown as Window;
    const name = doc.getElementById("name")!;
    // Two thirds of the field are scrolled out of the top of its container.
    makeVisibleRect(doc.getElementById("scroller")!, { left: 0, top: 100, width: 300, height: 200 });
    makeVisibleRect(name, { left: 0, top: 60, width: 200, height: 60 });
    Object.defineProperty(doc, "elementFromPoint", {
      configurable: true,
      // Above the container's top edge, the page around it is painted.
      value: (_x: number, y: number) => (y >= 100 ? name : doc.body)
    });
    expect(isElementFillableAndVisible(name, win)).toBe(true);
  });

  it("blocks fields whose text cannot be seen", () => {
    const dom = new JSDOM(
      `<!doctype html><html><body style="background-color: rgb(255, 255, 255)">
        <input id="faint-text" type="tel" style="color: rgba(0, 0, 0, 0.01)" />
        <input id="same-colour" type="tel" style="color: rgb(250, 250, 250); background-color: rgb(255, 255, 255)" />
        <input id="no-font" type="tel" style="font-size: 0px" />
        <input id="indented" type="tel" style="text-indent: -9999px" />
        <input id="clipped" type="tel" style="clip-path: circle(0px)" />
        <input id="ok" type="tel" style="color: rgb(20, 20, 20); font-size: 14px" />
      </body></html>`,
      { url: "https://shop.example/checkout" }
    );
    const doc = dom.window.document;
    const win = dom.window as unknown as Window;
    for (const id of ["faint-text", "same-colour", "no-font", "indented", "clipped", "ok"]) {
      makeVisibleRect(doc.getElementById(id)!, { left: 20, top: 20, width: 200, height: 30 });
    }
    for (const id of ["faint-text", "same-colour", "no-font", "indented", "clipped"]) {
      expect(isElementFillableAndVisible(doc.getElementById(id)!, win), id).toBe(false);
    }
    expect(isElementFillableAndVisible(doc.getElementById("ok")!, win)).toBe(true);
  });

  it("blocks CSS Color 4 faint, same-background and unparseable text colours fail-closed", () => {
    const dom = new JSDOM(
      `<!doctype html><html><body style="background-color: rgb(255, 255, 255)">
        <input id="target" type="text" />
      </body></html>`,
      { url: "https://shop.example/checkout" }
    );
    const doc = dom.window.document;
    const win = dom.window as unknown as Window;
    const input = doc.getElementById("target")!;
    makeVisibleRect(input, { left: 20, top: 20, width: 200, height: 30 });

    const originalGetComputedStyle = win.getComputedStyle.bind(win);
    let computedColour = "";
    Object.defineProperty(win, "getComputedStyle", {
      configurable: true,
      value: (el: Element) => {
        const real = originalGetComputedStyle(el);
        if (el !== input) return real;
        return new Proxy(real, {
          get(target, prop, receiver) {
            if (prop === "color") return computedColour;
            if (prop === "getPropertyValue") {
              return (name: string) =>
                name === "-webkit-text-fill-color" ? "" : target.getPropertyValue(name);
            }
            const value = Reflect.get(target, prop, receiver);
            return typeof value === "function" ? value.bind(target) : value;
          }
        });
      }
    });

    for (const invisible of [
      "oklch(0 0 0 / 0)",
      "oklch(1 0 0)",
      "oklab(1 0 0)",
      "color(srgb 1 1 1 / 0.1)",
      "color(srgb 1 1 1)",
      "color(display-p3 1 0 0 / 0.1)",
      "lab(50 0 0 / 0)",
      "lch(50 20 120 / 0.2)",
      "hwb(0 0% 0% / 0)",
      "not-a-valid-colour(1, 2, 3)"
    ]) {
      computedColour = invisible;
      expect(isElementFillableAndVisible(input, win), invisible).toBe(false);
    }

    for (const readable of ["oklch(0.2 0 0)", "color(srgb 0.05 0.05 0.05)"]) {
      computedColour = readable;
      expect(isElementFillableAndVisible(input, win), readable).toBe(true);
    }
  });
});
