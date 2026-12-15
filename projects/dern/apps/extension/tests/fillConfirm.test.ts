import { describe, expect, it, vi } from "vitest";
import { JSDOM } from "jsdom";
import { mountFillConfirmation } from "../src/confirm/fillConfirm.js";
import type { BgRequest } from "../src/shared/protocol.js";

async function setup(withBrowserVisibility = false) {
  const dom = new JSDOM(`<!doctype html><html><body><main id="root"></main></body></html>`, {
    url: "chrome-extension://dern/fillConfirm.html#token-1"
  });
  const doc = dom.window.document;
  const win = dom.window as unknown as Window;
  let clock = 1_000;
  const reports: Array<(isVisible: boolean) => void> = [];
  if (withBrowserVisibility) {
    class FakeIntersectionObserver {
      constructor(callback: (entries: Array<{ isVisible: boolean }>) => void) {
        reports.push((isVisible) => callback([{ isVisible }]));
      }
      observe() {}
      disconnect() {}
    }
    class FakeIntersectionObserverEntry {}
    Object.defineProperty(FakeIntersectionObserverEntry.prototype, "isVisible", { value: false });
    Object.assign(win, {
      IntersectionObserver: FakeIntersectionObserver,
      IntersectionObserverEntry: FakeIntersectionObserverEntry
    });
  }
  const answers: BgRequest[] = [];
  let failNextAnswer: string | null = null;
  const send = vi.fn(async (request: BgRequest) => {
    if (request.kind === "bg.getFillConfirmation") {
      return { itemName: "Corp Visa", itemKind: "#CreditCard", origin: "https://pay.example", fields: ["Card number", "Security code"] };
    }
    if (failNextAnswer) {
      const message = failNextAnswer;
      failNextAnswer = null;
      throw new Error(message);
    }
    answers.push(request);
    return { answered: true };
  });
  const userEvents = new WeakSet<Event>();
  await mountFillConfirmation(doc, win, doc.getElementById("root")!, {
    token: "token-1",
    send: send as never,
    isUserEvent: (event) => userEvents.has(event),
    now: () => clock
  });
  const button = (action: string) => doc.querySelector(`[data-action="${action}"]`) as HTMLButtonElement;
  const userClicks = (action: string) => {
    const event = new dom.window.MouseEvent("click", { bubbles: true, detail: 1 });
    userEvents.add(event);
    button(action).dispatchEvent(event);
  };
  return {
    doc,
    answers,
    reports,
    button,
    userClicks,
    advance: (ms: number) => {
      clock += ms;
    },
    failNextAnswer: (message: string) => {
      failNextAnswer = message;
    }
  };
}

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("Fill confirmation page", () => {
  it("names the item, the page and every field it will fill", async () => {
    const { doc } = await setup();
    expect(doc.body.textContent).toContain("Fill “Corp Visa”?");
    expect(doc.body.textContent).toContain("https://pay.example");
    expect(Array.from(doc.querySelectorAll("li")).map((li) => li.textContent)).toEqual(["Card number", "Security code"]);
  });

  it("approves only on a user's click after the page has been shown for a while", async () => {
    const { answers, button, userClicks, advance } = await setup();
    // A click the page script made, or one at once, does nothing.
    button("fill").click();
    userClicks("fill");
    await flush();
    expect(answers).toEqual([]);

    advance(600);
    userClicks("fill");
    await flush();
    expect(answers).toEqual([{ kind: "bg.answerFillConfirmation", token: "token-1", approved: true }]);
  });

  it("shows a refusal and lets the user try again", async () => {
    const { doc, answers, userClicks, advance, failNextAnswer } = await setup();
    advance(600);
    failNextAnswer("the confirmation was not visible; try again");
    userClicks("fill");
    await flush();
    expect(answers).toEqual([]);
    expect(doc.querySelector(".error")!.textContent).toMatch(/not visible/);
    userClicks("fill");
    await flush();
    expect(answers).toHaveLength(1);
  });

  it("also waits for the browser to report the page visible, where it can", async () => {
    const { answers, reports, userClicks, advance } = await setup(true);
    expect(reports).toHaveLength(1);
    advance(1_000);
    // The embedder made the frame invisible: the browser never saw it.
    userClicks("fill");
    await flush();
    expect(answers).toEqual([]);

    reports[0]!(true);
    advance(600);
    userClicks("fill");
    await flush();
    expect(answers).toEqual([{ kind: "bg.answerFillConfirmation", token: "token-1", approved: true }]);
  });

  it("cancels at once", async () => {
    const { answers, userClicks } = await setup();
    userClicks("cancel");
    await flush();
    expect(answers).toEqual([{ kind: "bg.answerFillConfirmation", token: "token-1", approved: false }]);
  });
});
