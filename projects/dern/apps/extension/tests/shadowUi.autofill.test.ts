import { describe, expect, it, vi } from "vitest";
import { JSDOM } from "jsdom";
import { AutofillController, type AutofillBridge } from "../src/content/autofill.js";
import { ClosedShadowUi, isValidUserGesture } from "../src/content/shadowUi.js";
import type { ItemDetail } from "../src/shared/protocol.js";

function setRect(el: Element, left = 20, top = 40, width = 220, height = 36): void {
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

describe("Closed Shadow DOM Isolation & User-Gesture Autofill", () => {
  it("mounts inline icon and dropdown strictly inside mode:'closed' Shadow DOM inaccessible to page JS", async () => {
    const dom = new JSDOM(
      `<!doctype html><html><body>
        <form id="f">
          <input id="user" name="username" type="text" autocomplete="username" />
          <input id="pw" name="password" type="password" autocomplete="current-password" />
        </form>
      </body></html>`,
      { url: "https://github.com/login" }
    );
    const doc = dom.window.document;
    const win = dom.window as unknown as Window;
    const userEl = doc.getElementById("user") as HTMLInputElement;
    const pwEl = doc.getElementById("pw") as HTMLInputElement;
    setRect(userEl, 20, 40);
    setRect(pwEl, 20, 90);

    const loginItem: ItemDetail = {
      vault: "at:space/did:plc:alice/academy.rawkode.dern.vault/personal",
      itemId: "item-gh",
      name: "GitHub",
      kind: "#Login",
      version: 1,
      fields: {
        username: "alice",
        password: "super-secret-password",
        totp: "GEZDGNBVGY3TQOJQ"
      },
      evaluated: {},
      notes: null,
      tags: [],
      favorite: false,
      archived: false,
      needsRotation: false,
      urls: [{ url: "https://github.com", mode: "domain" }],
      sections: []
    };

    const copied: string[] = [];
    const bridge: AutofillBridge = {
      getFrameMatches: vi.fn().mockResolvedValue({
        locked: false,
        pairingRequired: false,
        origin: "https://github.com",
        idnWarning: null,
        matches: [
          {
            vault: loginItem.vault,
            itemId: loginItem.itemId,
            name: loginItem.name,
            kind: loginItem.kind,
            hasTotp: true,
            urls: ["https://github.com"]
          }
        ]
      }),
      getItemForFill: vi.fn().mockResolvedValue(loginItem),
      getTotpForFill: vi.fn().mockResolvedValue({ code: "492817", period: 30, remaining: 22 }),
      getPrefs: vi.fn().mockResolvedValue({ autoCopyTotp: true, showInlineIcons: true }),
      stageCredentialSave: vi.fn().mockResolvedValue(undefined),
      getPendingSave: vi.fn().mockResolvedValue(null),
      commitPendingSave: vi.fn().mockResolvedValue(undefined),
      dismissPendingSave: vi.fn().mockResolvedValue(undefined),
      copyToClipboard: async (txt) => {
        copied.push(txt);
      }
    };

    const ui = new ClosedShadowUi(doc, win, { requireTrustedEvent: false });
    const ctrl = new AutofillController(doc, win, ui, bridge);
    ctrl.scanFrame();

    // Never auto-injects on load or focus!
    expect(userEl.value).toBe("");
    expect(pwEl.value).toBe("");
    await ctrl.handleFieldFocus(userEl);
    expect(userEl.value).toBe("");
    expect(pwEl.value).toBe("");

    // Page JS cannot access closed shadowRoot
    const portalHosts = doc.querySelectorAll("dern-ui-portal");
    expect(portalHosts.length).toBe(1);
    expect(portalHosts[0]!.shadowRoot).toBeNull();

    // Activate inline icon -> opens closed Shadow DOM dropdown
    const iconShadow = ui._getInternalShadowsForTest().icon!;
    const iconBtn = iconShadow.querySelector(".dern-icon-btn") as HTMLButtonElement;
    iconBtn.click();
    await new Promise((r) => setTimeout(r, 10));

    const ddHost = doc.querySelector("dern-ui-portal[data-dern-dropdown]");
    expect(ddHost?.shadowRoot).toBeNull();
    const ddShadow = ui._getInternalShadowsForTest().dropdown!;
    const itemBtn = ddShadow.querySelector(".dern-item-btn") as HTMLButtonElement;
    expect(itemBtn.textContent).toContain("GitHub");

    // Verify untrusted synthetic event check blocks page spoofing when requireTrusted=true
    expect(isValidUserGesture(new dom.window.Event("click"), true)).toBe(false);

    // Click item in dropdown -> fills credentials & auto-copies TOTP
    itemBtn.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(userEl.value).toBe("alice");
    expect(pwEl.value).toBe("super-secret-password");
    expect(copied).toEqual(["492817"]);
  });

  it("skips hidden TOTP/password fields during fill even after dropdown opens", async () => {
    const dom = new JSDOM(
      `<!doctype html><html><body>
        <form>
          <input id="user" autocomplete="username" />
          <input id="pw" type="password" style="opacity: 0" />
          <input id="totp" autocomplete="one-time-code" style="display: none" />
        </form>
      </body></html>`,
      { url: "https://github.com/login" }
    );
    const doc = dom.window.document;
    const win = dom.window as unknown as Window;
    const userEl = doc.getElementById("user") as HTMLInputElement;
    const pwEl = doc.getElementById("pw") as HTMLInputElement;
    const totpEl = doc.getElementById("totp") as HTMLInputElement;
    setRect(userEl, 20, 20);
    setRect(pwEl, 20, 70);
    setRect(totpEl, 20, 120);

    const ui = new ClosedShadowUi(doc, win, { requireTrustedEvent: false });
    const bridge: AutofillBridge = {
      getFrameMatches: vi.fn(),
      getItemForFill: vi.fn(),
      getTotpForFill: vi.fn().mockResolvedValue({ code: "123456", period: 30, remaining: 18 }),
      getPrefs: vi.fn().mockResolvedValue({ autoCopyTotp: false, showInlineIcons: true }),
      stageCredentialSave: vi.fn(),
      getPendingSave: vi.fn(),
      commitPendingSave: vi.fn(),
      dismissPendingSave: vi.fn()
    };
    const ctrl = new AutofillController(doc, win, ui, bridge);
    const res = await ctrl.performFillWithItem(userEl, {
      vault: "v",
      itemId: "i",
      name: "GitHub",
      kind: "#Login",
      version: 1,
      fields: { username: "alice", password: "secret", totp: "JBSWY3DPEHPK3PXP" },
      evaluated: {},
      notes: null,
      tags: [],
      favorite: false,
      archived: false,
      needsRotation: false,
      urls: [{ url: "https://github.com", mode: "domain" }],
      sections: []
    });

    expect(userEl.value).toBe("alice");
    expect(pwEl.value).toBe(""); // hidden opacity:0 blocked!
    expect(totpEl.value).toBe(""); // hidden display:none blocked!
    expect(res.filledFields).toEqual(["username"]);
  });

  it("autofills Credit Cards, Identities, and Inline Sign-up Password Generator", async () => {
    const dom = new JSDOM(
      `<!doctype html><html><body>
        <form id="cc-form">
          <input id="cc-name" autocomplete="cc-name" />
          <input id="cc-num" autocomplete="cc-number" />
          <input id="cc-mm" autocomplete="cc-exp-month" />
          <input id="cc-yy" autocomplete="cc-exp-year" maxlength="2" />
          <input id="cc-csc" autocomplete="cc-csc" />
        </form>
        <form id="id-form">
          <input id="fn" autocomplete="given-name" />
          <input id="ln" autocomplete="family-name" />
          <input id="em" autocomplete="email" />
          <input id="zip" autocomplete="postal-code" />
        </form>
        <form id="signup-form">
          <input id="new-pw" type="password" autocomplete="new-password" />
          <input id="conf-pw" type="password" name="confirm_password" />
        </form>
      </body></html>`,
      { url: "https://checkout.example.com/pay" }
    );
    const doc = dom.window.document;
    const win = dom.window as unknown as Window;
    for (const input of Array.from(doc.querySelectorAll("input")) as HTMLInputElement[]) {
      setRect(input, 10, 10, 200, 30);
    }

    const ui = new ClosedShadowUi(doc, win, { requireTrustedEvent: false });
    const noopBridge: AutofillBridge = {
      getFrameMatches: vi.fn(),
      getItemForFill: vi.fn(),
      getTotpForFill: vi.fn(),
      getPrefs: vi.fn().mockResolvedValue({ autoCopyTotp: true, showInlineIcons: true }),
      stageCredentialSave: vi.fn(),
      getPendingSave: vi.fn(),
      commitPendingSave: vi.fn(),
      dismissPendingSave: vi.fn()
    };
    const ctrl = new AutofillController(doc, win, ui, noopBridge);

    await ctrl.performFillWithItem(doc.getElementById("cc-num") as HTMLInputElement, {
      vault: "v",
      itemId: "cc1",
      name: "Corp Visa",
      kind: "#CreditCard",
      version: 1,
      fields: {
        holder: "Alice Example",
        number: "4111111111111111",
        expiry: "08/28",
        cvc: "731"
      },
      evaluated: {},
      notes: null,
      tags: [],
      favorite: false,
      archived: false,
      needsRotation: false,
      urls: [],
      sections: []
    });
    expect((doc.getElementById("cc-name") as HTMLInputElement).value).toBe("Alice Example");
    expect((doc.getElementById("cc-num") as HTMLInputElement).value).toBe("4111111111111111");
    expect((doc.getElementById("cc-mm") as HTMLInputElement).value).toBe("08");
    expect((doc.getElementById("cc-yy") as HTMLInputElement).value).toBe("28");
    expect((doc.getElementById("cc-csc") as HTMLInputElement).value).toBe("731");

    await ctrl.performFillWithItem(doc.getElementById("fn") as HTMLInputElement, {
      vault: "v",
      itemId: "id1",
      name: "Personal Identity",
      kind: "#Identity",
      version: 1,
      fields: {
        firstName: "Alice",
        lastName: "Example",
        email: "alice@example.com",
        postalCode: "94107"
      },
      evaluated: {},
      notes: null,
      tags: [],
      favorite: false,
      archived: false,
      needsRotation: false,
      urls: [],
      sections: []
    });
    expect((doc.getElementById("fn") as HTMLInputElement).value).toBe("Alice");
    expect((doc.getElementById("ln") as HTMLInputElement).value).toBe("Example");
    expect((doc.getElementById("em") as HTMLInputElement).value).toBe("alice@example.com");
    expect((doc.getElementById("zip") as HTMLInputElement).value).toBe("94107");

    const filled = ctrl.fillGeneratedPassword(
      doc.getElementById("new-pw") as HTMLInputElement,
      "Generated!Str0ng#Pass99"
    );
    expect(filled).toBe(2);
    expect((doc.getElementById("new-pw") as HTMLInputElement).value).toBe("Generated!Str0ng#Pass99");
    expect((doc.getElementById("conf-pw") as HTMLInputElement).value).toBe("Generated!Str0ng#Pass99");
  });
});
