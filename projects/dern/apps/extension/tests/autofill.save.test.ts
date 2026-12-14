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

  const userTypes = (el: HTMLInputElement, value: string) => {
    el.value = value;
    const event = new dom.window.Event("input", { bubbles: true });
    userEvents.add(event);
    el.dispatchEvent(event);
  };
  const submit = (byUser: boolean) => {
    const event = new dom.window.Event("submit", { cancelable: true });
    if (byUser) userEvents.add(event);
    form.dispatchEvent(event);
  };
  return { form, user, password, stageCredentialSave, userTypes, submit };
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
      "typed-by-alice"
    );

    password.value = "attacker-chosen";
    submit(true);
    await flush();
    expect(stageCredentialSave).toHaveBeenLastCalledWith(
      "https://bank.example/login",
      "alice",
      "typed-by-alice"
    );
    expect(stageCredentialSave).not.toHaveBeenCalledWith(expect.anything(), expect.anything(), "attacker-chosen");
  });
});
