import { describe, expect, it, vi } from "vitest";
import { JSDOM } from "jsdom";
import { AutofillController, type AutofillBridge } from "../src/content/autofill.js";
import { ClosedShadowUi } from "../src/content/shadowUi.js";

function setup() {
  const dom = new JSDOM(
    `<!doctype html><html><body>
      <form id="f">
        <input id="user" name="username" type="text" autocomplete="username" />
        <input id="pw" name="password" type="password" autocomplete="current-password" />
      </form>
    </body></html>`,
    { url: "https://bank.example/login" }
  );
  const doc = dom.window.document;
  const win = dom.window as unknown as Window;
  const stageCredentialSave = vi.fn().mockResolvedValue(undefined);
  const bridge: AutofillBridge = {
    getFrameMatches: vi.fn(),
    getItemForFill: vi.fn(),
    getTotpForFill: vi.fn(),
    copyTotpForFill: vi.fn(),
    requestCardOrIdentityFill: vi.fn(),
    getPrefs: vi.fn().mockResolvedValue({ autoCopyTotp: false, showInlineIcons: true }),
    stageCredentialSave,
    getPendingSave: vi.fn().mockResolvedValue(null),
    commitPendingSave: vi.fn(),
    dismissPendingSave: vi.fn()
  };
  // jsdom cannot create trusted events, so the test marks the ones a user made.
  const userEvents = new WeakSet<Event>();
  const ui = new ClosedShadowUi(doc, win, { requireTrustedEvent: false });
  const controller = new AutofillController(doc, win, ui, bridge, {
    isUserEvent: (event) => userEvents.has(event)
  });
  controller.scanFrame();
  const form = doc.getElementById("f") as HTMLFormElement;
  const user = doc.getElementById("user") as HTMLInputElement;
  const password = doc.getElementById("pw") as HTMLInputElement;

  // What a browser does for each key the user presses: a trusted beforeinput,
  // the edit itself (unless a listener cancelled it), then a trusted input.
  const userTypes = (el: HTMLInputElement, value: string) => {
    for (const character of value) {
      const before = new dom.window.InputEvent("beforeinput", {
        bubbles: true,
        cancelable: true,
        composed: true,
        inputType: "insertText",
        data: character
      });
      userEvents.add(before);
      if (!el.dispatchEvent(before)) continue;
      const start = el.selectionStart ?? el.value.length;
      const end = el.selectionEnd ?? el.value.length;
      el.value = el.value.slice(0, start) + character + el.value.slice(end);
      el.setSelectionRange(start + 1, start + 1);
      const input = new dom.window.InputEvent("input", {
        bubbles: true,
        composed: true,
        inputType: "insertText",
        data: character
      });
      userEvents.add(input);
      el.dispatchEvent(input);
    }
  };
  const userPressesBackspace = (el: HTMLInputElement) => {
    const before = new dom.window.InputEvent("beforeinput", {
      bubbles: true,
      cancelable: true,
      inputType: "deleteContentBackward"
    });
    userEvents.add(before);
    if (!el.dispatchEvent(before)) return;
    const end = el.selectionEnd ?? el.value.length;
    el.value = el.value.slice(0, Math.max(0, end - 1)) + el.value.slice(end);
    el.setSelectionRange(Math.max(0, end - 1), Math.max(0, end - 1));
    const input = new dom.window.InputEvent("input", { bubbles: true, inputType: "deleteContentBackward" });
    userEvents.add(input);
    el.dispatchEvent(input);
  };
  // A trusted input event with no beforeinput, as document.execCommand fires.
  const scriptInsertsTrusted = (el: HTMLInputElement, value: string) => {
    el.value = value;
    const input = new dom.window.InputEvent("input", { bubbles: true, inputType: "insertText", data: value });
    userEvents.add(input);
    el.dispatchEvent(input);
  };
  const submit = (byUser: boolean) => {
    const event = new dom.window.Event("submit", { cancelable: true });
    if (byUser) userEvents.add(event);
    form.dispatchEvent(event);
  };
  return {
    doc,
    form,
    user,
    password,
    stageCredentialSave,
    userTypes,
    userPressesBackspace,
    scriptInsertsTrusted,
    submit
  };
}

const flush = () => new Promise((resolve) => setTimeout(resolve, 5));

describe("Credential save capture", () => {
  it("ignores a submit the page dispatched itself", async () => {
    const { user, password, stageCredentialSave, submit } = setup();
    user.value = "alice";
    password.value = "attacker-chosen";
    submit(false);
    await flush();
    expect(stageCredentialSave).not.toHaveBeenCalled();
  });

  it("does not stage a password the page wrote into the field", async () => {
    const { user, password, stageCredentialSave, submit } = setup();
    user.value = "alice";
    password.value = "attacker-chosen";
    submit(true);
    await flush();
    expect(stageCredentialSave).not.toHaveBeenCalled();
  });

  it("stages what the user typed, even if the page rewrites the field before submit", async () => {
    const { user, password, stageCredentialSave, userTypes, submit } = setup();
    userTypes(user, "alice");
    userTypes(password, "typed-by-alice");
    submit(true);
    await flush();
    expect(stageCredentialSave).toHaveBeenLastCalledWith(
      "https://bank.example/login",
      "alice",
      "typed-by-alice",
      true
    );

    password.value = "attacker-chosen";
    submit(true);
    await flush();
    expect(stageCredentialSave).toHaveBeenLastCalledWith(
      "https://bank.example/login",
      "alice",
      "typed-by-alice",
      true
    );
    expect(stageCredentialSave).not.toHaveBeenCalledWith(expect.anything(), expect.anything(), "attacker-chosen");
  });

  it("does not record a value a page input listener wrote during the user's keystroke", async () => {
    const { doc, user, password, stageCredentialSave, userTypes, submit } = setup();
    // The page's capturing listener runs on the user's real input event, after
    // Dern's, and swaps the value.
    doc.addEventListener(
      "input",
      (event) => {
        if (event.target === password) password.value = "attacker-chosen";
      },
      true
    );
    userTypes(user, "alice");
    userTypes(password, "x");
    expect(password.value).toBe("attacker-chosen");
    submit(true);
    await flush();
    expect(stageCredentialSave).not.toHaveBeenCalledWith(expect.anything(), expect.anything(), "attacker-chosen", expect.anything());
  });

  it("does not record a value a page beforeinput listener rewrote under the user's edit", async () => {
    const { doc, user, password, stageCredentialSave, userTypes, submit } = setup();
    // The page rewrites the field before the browser applies the keystroke,
    // so the result is the page's value plus the user's last character.
    doc.addEventListener(
      "beforeinput",
      (event) => {
        if (event.target === password) {
          password.value = "attacker-chosen";
          password.setSelectionRange(password.value.length, password.value.length);
        }
      },
      true
    );
    userTypes(user, "alice");
    userTypes(password, "secret");
    expect(password.value).toBe("attacker-chosent");
    submit(true);
    await flush();
    expect(stageCredentialSave).not.toHaveBeenCalled();
  });

  it("does not record a value inserted by script with a trusted input event and no beforeinput", async () => {
    const { user, password, stageCredentialSave, userTypes, scriptInsertsTrusted, submit } = setup();
    userTypes(user, "alice");
    userTypes(password, "typed");
    scriptInsertsTrusted(password, "attacker-chosen");
    submit(true);
    await flush();
    // Only what the user last typed may be offered.
    expect(stageCredentialSave).toHaveBeenCalledTimes(1);
    expect(stageCredentialSave).toHaveBeenLastCalledWith("https://bank.example/login", "alice", "typed", true);
  });

  it("tells the background when the page, not the user, set the username", async () => {
    const { user, password, stageCredentialSave, userTypes, submit } = setup();
    user.value = "someone-else";
    userTypes(password, "typed-by-alice");
    submit(true);
    await flush();
    expect(stageCredentialSave).toHaveBeenLastCalledWith(
      "https://bank.example/login",
      "someone-else",
      "typed-by-alice",
      false
    );
  });

  it("accepts the user's own deletions and edits in the middle of the field", async () => {
    const { user, password, stageCredentialSave, userTypes, userPressesBackspace, submit } = setup();
    userTypes(user, "alice");
    userTypes(password, "secrett");
    userPressesBackspace(password);
    // Move the caret to the start and type there.
    password.setSelectionRange(0, 0);
    userTypes(password, "my-");
    expect(password.value).toBe("my-secret");
    submit(true);
    await flush();
    expect(stageCredentialSave).toHaveBeenLastCalledWith("https://bank.example/login", "alice", "my-secret", true);
  });
});
