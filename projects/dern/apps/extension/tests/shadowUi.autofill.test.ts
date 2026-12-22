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
      requestCardOrIdentityFill: vi.fn(),
      getPrefs: vi.fn().mockResolvedValue({ autoCopyTotp: true, showInlineIcons: true }),
      stageCredentialSave: vi.fn().mockResolvedValue(undefined),
      getPendingSave: vi.fn().mockResolvedValue(null),
      commitPendingSave: vi.fn().mockResolvedValue(undefined),
      dismissPendingSave: vi.fn().mockResolvedValue(undefined),
      copyTotpForFill: async (_vault, itemId) => {
        copied.push(itemId);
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
    expect(copied).toEqual([loginItem.itemId]);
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
      copyTotpForFill: vi.fn(),
      requestCardOrIdentityFill: vi.fn(),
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
    const cardItem: ItemDetail = {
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
    } as ItemDetail;
    const identityItem: ItemDetail = {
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
    } as ItemDetail;
    let nextToken = 0;
    const requestCardOrIdentityFill = vi.fn().mockImplementation(async () => ({ token: `t${++nextToken}` }));
    const getItemForFill = vi
      .fn()
      .mockImplementation(async (_vault: string, itemId: string) => (itemId === "cc1" ? cardItem : identityItem));
    const noopBridge: AutofillBridge = {
      getFrameMatches: vi.fn(),
      getItemForFill,
      getTotpForFill: vi.fn(),
      copyTotpForFill: vi.fn(),
      requestCardOrIdentityFill,
      getPrefs: vi.fn().mockResolvedValue({ autoCopyTotp: true, showInlineIcons: true }),
      stageCredentialSave: vi.fn(),
      getPendingSave: vi.fn(),
      commitPendingSave: vi.fn(),
      dismissPendingSave: vi.fn()
    };
    const ctrl = new AutofillController(doc, win, ui, noopBridge);

    // A card or identity is never filled without the user's confirmation.
    await ctrl.performFillWithItem(doc.getElementById("cc-num") as HTMLInputElement, cardItem);
    expect((doc.getElementById("cc-num") as HTMLInputElement).value).toBe("");

    // Choosing the card asks for a confirmation listing the fields it fills.
    await ctrl.fillFromUserSelection(doc.getElementById("cc-num") as HTMLInputElement, {
      vault: "v",
      itemId: "cc1",
      name: "Corp Visa",
      kind: "#CreditCard",
      hasTotp: false,
      urls: []
    });
    expect(getItemForFill).not.toHaveBeenCalled();
    expect(requestCardOrIdentityFill).toHaveBeenLastCalledWith("https://checkout.example.com/pay", "v", "cc1", [
      "Name on card",
      "Card number",
      "Expiry month",
      "Expiry year",
      "Security code"
    ]);
    // Once the user approves, the item is collected with the approval.
    await ctrl.completeConfirmedFill("t1");
    expect(getItemForFill).toHaveBeenLastCalledWith("v", "cc1", "https://checkout.example.com/pay", "t1");
    expect((doc.getElementById("cc-name") as HTMLInputElement).value).toBe("Alice Example");
    expect((doc.getElementById("cc-num") as HTMLInputElement).value).toBe("4111111111111111");
    expect((doc.getElementById("cc-mm") as HTMLInputElement).value).toBe("08");
    expect((doc.getElementById("cc-yy") as HTMLInputElement).value).toBe("28");
    expect((doc.getElementById("cc-csc") as HTMLInputElement).value).toBe("731");

    await ctrl.requestCardOrIdentityFill(doc.getElementById("fn") as HTMLInputElement, {
      vault: "v",
      itemId: "id1",
      kind: "#Identity"
    });
    expect(requestCardOrIdentityFill).toHaveBeenLastCalledWith("https://checkout.example.com/pay", "v", "id1", [
      "First name",
      "Last name",
      "Email",
      "Postal code"
    ]);
    // A field the page adds after the user saw the list is not filled.
    const late = doc.createElement("input");
    late.setAttribute("autocomplete", "tel");
    doc.getElementById("id-form")!.appendChild(late);
    setRect(late, 10, 10, 200, 30);
    await ctrl.completeConfirmedFill("t2");
    expect((doc.getElementById("fn") as HTMLInputElement).value).toBe("Alice");
    expect((doc.getElementById("ln") as HTMLInputElement).value).toBe("Example");
    expect((doc.getElementById("em") as HTMLInputElement).value).toBe("alice@example.com");
    expect((doc.getElementById("zip") as HTMLInputElement).value).toBe("94107");
    expect(late.value).toBe("");
    // A token is used once.
    getItemForFill.mockClear();
    await ctrl.completeConfirmedFill("t2");
    expect(getItemForFill).not.toHaveBeenCalled();

    const filled = ctrl.fillGeneratedPassword(
      doc.getElementById("new-pw") as HTMLInputElement,
      "Generated!Str0ng#Pass99"
    );
    expect(filled).toBe(2);
    expect((doc.getElementById("new-pw") as HTMLInputElement).value).toBe("Generated!Str0ng#Pass99");
    expect((doc.getElementById("conf-pw") as HTMLInputElement).value).toBe("Generated!Str0ng#Pass99");
  });

  it("opens unified closed-Shadow-DOM inline generator popover with presets, ambiguous toggle, strength meter, Use Password, and Fill & Save", async () => {
    const dom = new JSDOM(
      `<!doctype html><html><body>
        <form id="signup-form">
          <input id="signup-user" name="username" autocomplete="username" value="alice@example.com" />
          <input id="signup-new-pw" type="password" autocomplete="new-password" />
          <input id="signup-conf-pw" type="password" name="confirm_password" />
        </form>
      </body></html>`,
      { url: "https://github.com/signup" }
    );
    const doc = dom.window.document;
    const win = dom.window as unknown as Window;
    const userEl = doc.getElementById("signup-user") as HTMLInputElement;
    const newPwEl = doc.getElementById("signup-new-pw") as HTMLInputElement;
    const confPwEl = doc.getElementById("signup-conf-pw") as HTMLInputElement;
    setRect(userEl, 20, 20);
    setRect(newPwEl, 20, 70);
    setRect(confPwEl, 20, 120);

    const stagedCalls: Array<{ pageUrl: string; username: string; password: string }> = [];
    const committedCalls: Array<{ pageUrl: string; targetVault: string; mode: string }> = [];

    const bridge: AutofillBridge = {
      getFrameMatches: vi.fn().mockResolvedValue({
        locked: false,
        pairingRequired: false,
        origin: "https://github.com",
        idnWarning: null,
        matches: []
      }),
      getItemForFill: vi.fn(),
      getTotpForFill: vi.fn(),
      copyTotpForFill: vi.fn(),
      requestCardOrIdentityFill: vi.fn(),
      getPrefs: vi.fn().mockResolvedValue({ autoCopyTotp: true, showInlineIcons: true }),
      stageCredentialSave: vi.fn().mockImplementation(async (pageUrl, username, password) => {
        stagedCalls.push({ pageUrl, username, password });
      }),
      getPendingSave: vi.fn().mockImplementation(async () => ({
        origin: "https://github.com",
        url: "https://github.com/signup",
        username: stagedCalls[stagedCalls.length - 1]?.username ?? "",
        existingMatch: null,
        writableVaults: [
          { vault: "v1", name: "Personal", epoch: 1, role: "owner", itemCount: 1 }
        ]
      })),
      commitPendingSave: vi.fn().mockImplementation(async (pageUrl, targetVault, mode) => {
        committedCalls.push({ pageUrl, targetVault, mode });
      }),
      dismissPendingSave: vi.fn().mockResolvedValue(undefined)
    };

    const ui = new ClosedShadowUi(doc, win, { requireTrustedEvent: false });
    const ctrl = new AutofillController(doc, win, ui, bridge);
    ctrl.scanFrame();

    await ctrl.openSuggestionsForAnchor(newPwEl);
    const ddHost = doc.querySelector("dern-ui-portal[data-dern-dropdown]");
    expect(ddHost?.shadowRoot).toBeNull();

    const ddShadow = ui._getInternalShadowsForTest().dropdown!;
    expect(ddShadow.querySelector("[data-dern-inline-generator]")).not.toBeNull();

    const outputBox = ddShadow.querySelector("[data-gen-output]") as HTMLDivElement;
    const strengthBadge = ddShadow.querySelector("[data-gen-strength]") as HTMLSpanElement;
    expect(strengthBadge.textContent).toMatch(/Strong/i);

    // Adjust length slider + toggle ambiguous characters
    const lenRange = ddShadow.querySelector("[data-gen-length]") as HTMLInputElement;
    lenRange.value = "28";
    lenRange.dispatchEvent(new dom.window.Event("input"));
    expect([...outputBox.textContent!]).toHaveLength(28);
    expect(/[0O1lI]/.test(outputBox.textContent!)).toBe(false);

    const ambCb = ddShadow.querySelector("[data-gen-ambiguous]") as HTMLInputElement;
    ambCb.checked = false;
    ambCb.dispatchEvent(new dom.window.Event("change"));

    // Switch across Passphrase, PIN, and Token presets
    (ddShadow.querySelector('[data-gen-preset="passphrase"]') as HTMLButtonElement).click();
    const wordsRange = ddShadow.querySelector("[data-gen-words]") as HTMLInputElement;
    wordsRange.value = "4";
    wordsRange.dispatchEvent(new dom.window.Event("input"));
    expect(outputBox.textContent!.split("-")).toHaveLength(4);
    expect(strengthBadge.textContent).toMatch(/Fair • 48 bits/i);

    (ddShadow.querySelector('[data-gen-preset="pin"]') as HTMLButtonElement).click();
    expect(outputBox.textContent!).toMatch(/^\d{6}$/);
    expect(strengthBadge.textContent).toMatch(/Weak/i);

    (ddShadow.querySelector('[data-gen-preset="apiToken"]') as HTMLButtonElement).click();
    expect(strengthBadge.textContent).toMatch(/Strong • 256 bits/i);

    // Switch back to Passphrase, click Regenerate, then "Use Password"
    (ddShadow.querySelector('[data-gen-preset="passphrase"]') as HTMLButtonElement).click();
    const firstPhrase = outputBox.textContent!;
    (ddShadow.querySelector('[data-action="regenerate"]') as HTMLButtonElement).click();
    const secondPhrase = outputBox.textContent!;
    expect(secondPhrase.split("-")).toHaveLength(4);
    expect(secondPhrase).not.toBe(firstPhrase);

    (ddShadow.querySelector('[data-action="use-generated"]') as HTMLButtonElement).click();
    expect(newPwEl.value).toBe(secondPhrase);
    expect(confPwEl.value).toBe(secondPhrase);

    // Reopen popover -> test one-click "Fill & Save"
    await ctrl.openSuggestionsForAnchor(newPwEl);
    const ddShadow2 = ui._getInternalShadowsForTest().dropdown!;
    const generatedForSave = (ddShadow2.querySelector("[data-gen-output]") as HTMLDivElement).textContent!;
    (ddShadow2.querySelector('[data-action="fill-and-save-generated"]') as HTMLButtonElement).click();

    await new Promise((r) => setTimeout(r, 20));
    expect(newPwEl.value).toBe(generatedForSave);
    expect(confPwEl.value).toBe(generatedForSave);
    expect(stagedCalls).toEqual([
      {
        pageUrl: "https://github.com/signup",
        username: "alice@example.com",
        password: generatedForSave
      }
    ]);

    // Immediate closed-Shadow-DOM save confirmation banner is displayed
    const bannerHost = doc.querySelector("dern-ui-portal[data-dern-save-banner]");
    expect(bannerHost?.shadowRoot).toBeNull();
    const bannerShadow = ui._getInternalShadowsForTest().banner!;
    expect(bannerShadow.textContent).toContain("alice@example.com");

    const saveBtn = bannerShadow.querySelector(".dern-btn-primary") as HTMLButtonElement;
    saveBtn.click();
    await new Promise((r) => setTimeout(r, 15));
    expect(committedCalls).toEqual([
      {
        pageUrl: "https://github.com/signup",
        targetVault: "v1",
        mode: "create"
      }
    ]);
  });

  it("refuses to fill a confirmed card control if its classified kind mutates before completion", async () => {
    const dom = new JSDOM(
      `<!doctype html><html><body>
        <form id="f">
          <input id="f1" autocomplete="cc-name" />
          <input id="f2" autocomplete="cc-number" />
        </form>
      </body></html>`,
      { url: "https://checkout.example.com/pay" }
    );
    const doc = dom.window.document;
    const win = dom.window as unknown as Window;
    const f1 = doc.getElementById("f1") as HTMLInputElement;
    const f2 = doc.getElementById("f2") as HTMLInputElement;
    setRect(f1, 20, 40, 200, 30);
    setRect(f2, 20, 80, 200, 30);

    const cardItem: ItemDetail = {
      vault: "v",
      itemId: "cc1",
      name: "Corp Visa",
      kind: "#CreditCard",
      version: 1,
      fields: {
        holder: "Alice Example",
        number: "4111111111111111",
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
    } as ItemDetail;

    const ui = new ClosedShadowUi(doc, win, { minimumVisibleMs: 0 });
    const bridge: AutofillBridge = {
      getFrameMatches: vi.fn(),
      getItemForFill: vi.fn().mockResolvedValue(cardItem),
      getTotpForFill: vi.fn(),
      copyTotpForFill: vi.fn(),
      requestCardOrIdentityFill: vi.fn().mockResolvedValue({ token: "t-reclassify" }),
      getPrefs: vi.fn().mockResolvedValue({ autoCopyTotp: true, showInlineIcons: true }),
      stageCredentialSave: vi.fn(),
      getPendingSave: vi.fn(),
      commitPendingSave: vi.fn(),
      dismissPendingSave: vi.fn()
    };
    const ctrl = new AutofillController(doc, win, ui, bridge);

    await ctrl.requestCardOrIdentityFill(f1, { vault: "v", itemId: "cc1", kind: "#CreditCard" });
    // Page script mutates f1 from holder name to security code after confirmation.
    f1.setAttribute("autocomplete", "cc-csc");

    await ctrl.completeConfirmedFill("t-reclassify");
    expect(f1.value).toBe("");
    expect(f2.value).toBe("4111111111111111");
  });

  it("suppresses in-frame icon, dropdown and save banner inside nested frames without browser visibility reporting", async () => {
    const parentDom = new JSDOM(`<!doctype html><html><body><iframe id="nested"></iframe></body></html>`, {
      url: "https://auth.example.com/"
    });
    const iframe = parentDom.window.document.getElementById("nested") as HTMLIFrameElement;
    const win = iframe.contentWindow as unknown as Window;
    const doc = iframe.contentDocument!;
    doc.open();
    doc.write(
      `<!doctype html><html><body>
        <form id="f">
          <input id="user" name="username" type="text" autocomplete="username" />
          <input id="pw" name="password" type="password" autocomplete="current-password" />
        </form>
      </body></html>`
    );
    doc.close();
    expect(win.top).not.toBe(win);
    // Simulate a non-Chromium browser lacking IntersectionObserverEntry.prototype.isVisible.
    Object.defineProperty(win, "IntersectionObserverEntry", {
      configurable: true,
      value: { prototype: {} }
    });
    const userEl = doc.getElementById("user") as HTMLInputElement;
    const pwEl = doc.getElementById("pw") as HTMLInputElement;
    userEl.value = "alice";
    pwEl.value = "secret-pass";
    setRect(userEl, 20, 40);
    setRect(pwEl, 20, 90);

    const ui = new ClosedShadowUi(doc, win, { minimumVisibleMs: 0 });
    const stageCredentialSave = vi.fn();
    const getPendingSave = vi.fn().mockResolvedValue({ origin: "https://auth.example.com", username: "alice", existingMatch: null, vaults: [] });
    const getFrameMatches = vi.fn();
    const bridge: AutofillBridge = {
      getFrameMatches,
      getItemForFill: vi.fn(),
      getTotpForFill: vi.fn(),
      copyTotpForFill: vi.fn(),
      requestCardOrIdentityFill: vi.fn(),
      getPrefs: vi.fn().mockResolvedValue({ autoCopyTotp: true, showInlineIcons: true }),
      stageCredentialSave,
      getPendingSave,
      commitPendingSave: vi.fn(),
      dismissPendingSave: vi.fn()
    };
    const ctrl = new AutofillController(doc, win, ui, bridge);

    await ctrl.handleFieldFocus(userEl);
    await ctrl.openSuggestionsForAnchor(userEl);
    await ctrl.handleCredentialSubmission(doc.getElementById("f") as HTMLFormElement);
    await ctrl.checkAndPromptPendingSaveOnLoad();

    expect(doc.querySelector("dern-ui-portal")).toBeNull();
    expect(getFrameMatches).not.toHaveBeenCalled();
    expect(stageCredentialSave).not.toHaveBeenCalled();
    expect(getPendingSave).not.toHaveBeenCalled();
  });
});
