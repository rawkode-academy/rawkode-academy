/**
 * Dern's fill confirmation page.
 *
 * A card or identity is released to a web page only when the user approves it
 * here. This page is an extension page, shown in a frame by the top frame's
 * content script: it runs in an extension process, so neither the web page nor
 * a compromised renderer or content script can click it for the user. It lists
 * the fields the page will receive, so a field the page hid from the user is
 * named before anything is filled.
 *
 * A click only counts once the page has been shown for `minimumVisibleMs` and,
 * where the browser reports visibility (IntersectionObserver v2), the browser
 * has seen it visible for that long; the background also asks the top frame
 * whether the frame holding this page was presented unobstructed.
 */

import type { BgRequest, FillConfirmationDetails } from "../shared/protocol.js";
import { browserReportsVisibility, DEFAULT_MINIMUM_VISIBLE_MS } from "../content/presentation.js";

export interface FillConfirmationOptions {
  token: string;
  send: <T>(request: BgRequest) => Promise<T>;
  /** Defaults to `event.isTrusted`; tests replace it because jsdom cannot make trusted events. */
  isUserEvent?: (event: Event) => boolean;
  now?: () => number;
  minimumVisibleMs?: number;
}

function element<K extends keyof HTMLElementTagNameMap>(
  doc: Document,
  tag: K,
  className?: string,
  text?: string
): HTMLElementTagNameMap[K] {
  const el = doc.createElement(tag);
  if (className) el.className = className;
  if (text !== undefined) el.textContent = text;
  return el;
}

export async function mountFillConfirmation(
  doc: Document,
  win: Window,
  root: HTMLElement,
  options: FillConfirmationOptions
): Promise<void> {
  const isUserEvent = options.isUserEvent ?? ((event: Event) => event.isTrusted === true);
  const now = options.now ?? (() => Date.now());
  const minimumVisibleMs = options.minimumVisibleMs ?? DEFAULT_MINIMUM_VISIBLE_MS;

  root.replaceChildren(element(doc, "div", "header", "Dern"));
  let details: FillConfirmationDetails;
  try {
    details = await options.send<FillConfirmationDetails>({ kind: "bg.getFillConfirmation", token: options.token });
  } catch (err) {
    const body = element(doc, "div", "body");
    body.appendChild(element(doc, "div", "error", err instanceof Error ? err.message : String(err)));
    root.appendChild(body);
    return;
  }

  const kindName = details.itemKind === "#CreditCard" ? "card" : "identity";
  const body = element(doc, "div", "body");
  body.appendChild(element(doc, "div", "title", `Fill “${details.itemName}”?`));
  body.appendChild(element(doc, "div", "origin", `Into a form on ${details.origin}`));
  body.appendChild(element(doc, "div", "lead", `Dern fills these fields where the ${kindName} has a value:`));
  const list = element(doc, "ul", "fields");
  for (const field of details.fields) {
    list.appendChild(element(doc, "li", undefined, field));
  }
  body.appendChild(list);
  const error = element(doc, "div", "error");
  error.hidden = true;
  body.appendChild(error);

  const actions = element(doc, "div", "actions");
  const cancel = element(doc, "button", undefined, "Cancel");
  cancel.type = "button";
  cancel.setAttribute("data-action", "cancel");
  const fill = element(doc, "button", "primary", "Fill");
  fill.type = "button";
  fill.setAttribute("data-action", "fill");
  actions.append(cancel, fill);
  root.append(body, actions);

  const shownAt = now();
  let browserVisibleSince: number | null = null;
  const reportsVisibility = browserReportsVisibility(win);
  if (reportsVisibility) {
    const Observer = (win as unknown as { IntersectionObserver: typeof IntersectionObserver }).IntersectionObserver;
    try {
      new Observer(
        (entries) => {
          for (const entry of entries as Array<IntersectionObserverEntry & { isVisible?: boolean }>) {
            if (entry.isVisible === true) {
              if (browserVisibleSince === null) browserVisibleSince = now();
            } else {
              browserVisibleSince = null;
            }
          }
        },
        { threshold: [0, 1], trackVisibility: true, delay: 100 } as IntersectionObserverInit
      ).observe(actions);
    } catch {
      // Without the observer no click is accepted.
    }
  }
  const seenLongEnough = (): boolean => {
    if (doc.visibilityState === "hidden") return false;
    if (now() - shownAt < minimumVisibleMs) return false;
    if (!reportsVisibility) return true;
    return browserVisibleSince !== null && now() - browserVisibleSince >= minimumVisibleMs;
  };

  let answering = false;
  const answer = async (approved: boolean): Promise<void> => {
    if (answering) return;
    answering = true;
    fill.disabled = true;
    cancel.disabled = true;
    try {
      await options.send({ kind: "bg.answerFillConfirmation", token: options.token, approved });
    } catch (err) {
      error.textContent = err instanceof Error ? err.message : String(err);
      error.hidden = false;
      answering = false;
      fill.disabled = false;
      cancel.disabled = false;
    }
  };

  fill.addEventListener("click", (event) => {
    if (!isUserEvent(event) || !seenLongEnough()) return;
    void answer(true);
  });
  cancel.addEventListener("click", (event) => {
    if (!isUserEvent(event)) return;
    void answer(false);
  });
  doc.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && isUserEvent(event)) void answer(false);
  });
}
