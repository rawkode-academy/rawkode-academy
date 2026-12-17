import { generatePassword } from "../shared/passwordGen.js";
import { parseStrictPageOrigin } from "../shared/origin.js";
import type {
  ExtensionMatchSummary,
  ItemDetail,
  PendingSavePreview,
  TotpResult
} from "../shared/protocol.js";
import { browserReportsVisibility } from "./presentation.js";
import { ClosedShadowUi } from "./shadowUi.js";
import { isElementFillableAndVisible, type FillableElement } from "./visibility.js";

export type ClassifiedFieldKind =
  | "username"
  | "password"
  | "newPassword"
  | "confirmPassword"
  | "totp"
  | "ccName"
  | "ccNumber"
  | "ccExp"
  | "ccExpMonth"
  | "ccExpYear"
  | "ccCsc"
  | "idFirstName"
  | "idMiddleName"
  | "idLastName"
  | "idFullName"
  | "idEmail"
  | "idPhone"
  | "idStreet"
  | "idCity"
  | "idRegion"
  | "idPostalCode"
  | "idCountry"
  | "idCompany"
  | "idBirthDate";

export interface ClassifiedField {
  element: FillableElement;
  kind: ClassifiedFieldKind;
}

export interface AutofillBridge {
  getFrameMatches(
    pageUrl: string,
    includeCardsAndIdentities: boolean
  ): Promise<{
    locked: boolean;
    pairingRequired: boolean;
    origin: string | null;
    idnWarning: string | null;
    matches: ExtensionMatchSummary[];
  }>;
  getItemForFill(
    vault: string,
    itemId: string,
    pageUrl: string,
    confirmationToken?: string
  ): Promise<ItemDetail>;
  /**
   * Asks the user, in Dern's confirmation page, to approve filling a card or
   * identity into the listed fields of this frame.
   */
  requestCardOrIdentityFill(
    pageUrl: string,
    vault: string,
    itemId: string,
    fields: string[]
  ): Promise<{ token: string }>;
  getTotpForFill(vault: string, itemId: string, pageUrl: string): Promise<TotpResult>;
  getPrefs(): Promise<{ autoCopyTotp: boolean; showInlineIcons: boolean }>;
  /**
   * `usernameFromUser` is true when the user typed the username or Dern filled
   * it; a username the page set may not pick which saved login is updated.
   */
  stageCredentialSave(
    pageUrl: string,
    username: string,
    password: string,
    usernameFromUser: boolean
  ): Promise<void>;
  getPendingSave(pageUrl: string): Promise<PendingSavePreview | null>;
  commitPendingSave(
    pageUrl: string,
    targetVault: string,
    mode: "update" | "create",
    customName?: string
  ): Promise<void>;
  dismissPendingSave(): Promise<void>;
  copyToClipboard?(text: string): Promise<void>;
}

/** Field kinds a card fills. */
const CARD_FIELD_KINDS: ReadonlySet<ClassifiedFieldKind> = new Set<ClassifiedFieldKind>([
  "ccName",
  "ccNumber",
  "ccExp",
  "ccExpMonth",
  "ccExpYear",
  "ccCsc"
]);
/** Field kinds an identity fills. */
const IDENTITY_FIELD_KINDS: ReadonlySet<ClassifiedFieldKind> = new Set<ClassifiedFieldKind>([
  "idFirstName",
  "idMiddleName",
  "idLastName",
  "idFullName",
  "idEmail",
  "username",
  "idPhone",
  "idStreet",
  "idCity",
  "idRegion",
  "idPostalCode",
  "idCountry",
  "idCompany",
  "idBirthDate"
]);
/** How each field is named to the user in the fill confirmation. */
const FIELD_LABELS: Partial<Record<ClassifiedFieldKind, string>> = {
  ccName: "Name on card",
  ccNumber: "Card number",
  ccExp: "Expiry date",
  ccExpMonth: "Expiry month",
  ccExpYear: "Expiry year",
  ccCsc: "Security code",
  idFirstName: "First name",
  idMiddleName: "Middle name",
  idLastName: "Last name",
  idFullName: "Full name",
  idEmail: "Email",
  username: "Username or email",
  idPhone: "Phone",
  idStreet: "Street address",
  idCity: "City",
  idRegion: "State or region",
  idPostalCode: "Postal code",
  idCountry: "Country",
  idCompany: "Company",
  idBirthDate: "Birth date"
};

/** The controls a card or identity fill will write, fixed before the user confirms. */
interface CardOrIdentityFillPlan {
  anchor: FillableElement | null;
  vault: string;
  itemId: string;
  controls: Map<Element, ClassifiedFieldKind>;
}

function getFieldHints(el: FillableElement): string {
  const parts = [
    el.getAttribute("autocomplete") ?? "",
    el.getAttribute("name") ?? "",
    el.getAttribute("id") ?? "",
    el.getAttribute("placeholder") ?? "",
    el.getAttribute("aria-label") ?? ""
  ];
  return parts.join(" ").toLowerCase();
}

export function classifyField(el: FillableElement): ClassifiedFieldKind | null {
  const tag = el.tagName.toUpperCase();
  const type = tag === "INPUT" ? (el as HTMLInputElement).type.toLowerCase() : tag.toLowerCase();
  if (type === "hidden" || type === "submit" || type === "button" || type === "checkbox" || type === "radio") {
    return null;
  }

  const ac = (el.getAttribute("autocomplete") ?? "").trim().toLowerCase().split(/\s+/).pop() ?? "";
  const hints = getFieldHints(el);

  // Explicit autocomplete tokens take highest precedence
  if (ac === "one-time-code") return "totp";
  if (ac === "current-password") return "password";
  if (ac === "new-password") return "newPassword";
  if (ac === "username") return "username";
  if (ac === "cc-name") return "ccName";
  if (ac === "cc-number") return "ccNumber";
  if (ac === "cc-exp") return "ccExp";
  if (ac === "cc-exp-month") return "ccExpMonth";
  if (ac === "cc-exp-year") return "ccExpYear";
  if (ac === "cc-csc") return "ccCsc";
  if (ac === "given-name") return "idFirstName";
  if (ac === "additional-name") return "idMiddleName";
  if (ac === "family-name") return "idLastName";
  if (ac === "name") return "idFullName";
  if (ac === "email") return "idEmail";
  if (ac === "tel") return "idPhone";
  if (ac === "street-address" || ac === "address-line1") return "idStreet";
  if (ac === "address-level2") return "idCity";
  if (ac === "address-level1") return "idRegion";
  if (ac === "postal-code") return "idPostalCode";
  if (ac === "country" || ac === "country-name") return "idCountry";
  if (ac === "organization") return "idCompany";
  if (ac === "bday") return "idBirthDate";

  if (type === "password") {
    if (/(confirm|retype|repeat|verify)[_-]?(pass|pw)/.test(hints)) return "confirmPassword";
    if (/(new|create|signup|register)[_-]?(pass|pw)/.test(hints)) return "newPassword";
    return "password";
  }

  if (/(totp|2fa|mfa|otp|one[-_ ]?time[-_ ]?code|auth[-_ ]?code|verification[-_ ]?code)/.test(hints)) {
    return "totp";
  }
  if (/(card[-_ ]?number|cc[-_ ]?num|pan\b)/.test(hints)) return "ccNumber";
  if (/(cvc|cvv|csc|security[-_ ]?code)/.test(hints)) return "ccCsc";
  if (/(exp[-_ ]?month|cc[-_ ]?month)/.test(hints)) return "ccExpMonth";
  if (/(exp[-_ ]?year|cc[-_ ]?year)/.test(hints)) return "ccExpYear";
  if (/(expir|mm\/yy|cc[-_ ]?exp)/.test(hints)) return "ccExp";
  if (/(card[-_ ]?holder|name[-_ ]?on[-_ ]?card|cc[-_ ]?name)/.test(hints)) return "ccName";

  if (type === "email") return "username";
  if (type === "tel") return "idPhone";
  if (/(user(name)?|login|account|email|handle|identifier)/.test(hints)) return "username";
  if (/(first[-_ ]?name|fname|given[-_ ]?name)/.test(hints)) return "idFirstName";
  if (/(last[-_ ]?name|lname|surname|family[-_ ]?name)/.test(hints)) return "idLastName";
  if (/(postal|zip[-_ ]?code)/.test(hints)) return "idPostalCode";
  if (/(street|address)/.test(hints)) return "idStreet";
  if (/(city|locality)/.test(hints)) return "idCity";
  if (/(state|province|region)/.test(hints)) return "idRegion";
  if (/(country)/.test(hints)) return "idCountry";
  if (/(company|organization)/.test(hints)) return "idCompany";

  return null;
}

export function setControlValueSafely(
  el: FillableElement,
  value: string,
  win: Window
): void {
  const tag = el.tagName.toUpperCase();
  if (tag === "SELECT") {
    const sel = el as HTMLSelectElement;
    const match = Array.from(sel.options).find(
      (opt) => opt.value === value || opt.textContent?.trim() === value
    );
    if (match) {
      sel.value = match.value;
    } else {
      sel.value = value;
    }
  } else {
    const proto =
      tag === "TEXTAREA"
        ? (win as unknown as { HTMLTextAreaElement?: typeof HTMLTextAreaElement }).HTMLTextAreaElement?.prototype
        : (win as unknown as { HTMLInputElement?: typeof HTMLInputElement }).HTMLInputElement?.prototype;
    const setter = proto ? Object.getOwnPropertyDescriptor(proto, "value")?.set : undefined;
    if (setter) {
      setter.call(el, value);
    } else {
      el.value = value;
    }
  }
  const EventCtor = (win as unknown as { Event?: typeof Event }).Event ?? Event;
  el.dispatchEvent(new EventCtor("input", { bubbles: true, composed: true }));
  el.dispatchEvent(new EventCtor("change", { bubbles: true }));
}

function parseExpiry(expiry: string): { mm: string; yy: string; yyyy: string } | null {
  const m = /^(\d{2})\/(\d{2}|\d{4})$/.exec(expiry.trim());
  if (!m || !m[1] || !m[2]) return null;
  const mm = m[1];
  const yy = m[2].length === 4 ? m[2].slice(2) : m[2];
  const yyyy = m[2].length === 4 ? m[2] : `20${m[2]}`;
  return { mm, yy, yyyy };
}

/** A user edit announced by `beforeinput`, checked when its `input` arrives. */
interface PendingEdit {
  before: string;
  selectionStart: number | null;
  selectionEnd: number | null;
  inputType: string;
  data: string | null;
}

function selectionOf(el: HTMLInputElement | HTMLTextAreaElement): { start: number | null; end: number | null } {
  try {
    return { start: el.selectionStart, end: el.selectionEnd };
  } catch {
    // Inputs such as type="email" have no selection API.
    return { start: null, end: null };
  }
}

/** The text an edit inserts, as an `<input>` would store it. */
function insertedText(event: InputEvent, el: Element): string | null {
  let text = typeof event.data === "string" ? event.data : null;
  if (text === null) {
    try {
      text = event.dataTransfer?.getData("text/plain") ?? null;
    } catch {
      text = null;
    }
  }
  if (text !== null && el.tagName.toUpperCase() === "INPUT") {
    text = text.replace(/[\r\n]/g, "");
  }
  return text;
}

/** True when `after` is `before` with one contiguous range replaced by `inserted`. */
function isRangeReplacement(before: string, after: string, inserted: string): boolean {
  const kept = after.length - inserted.length;
  if (kept < 0 || kept > before.length) return false;
  for (let at = 0; at <= kept; at += 1) {
    if (after.slice(at, at + inserted.length) !== inserted) continue;
    const head = after.slice(0, at);
    const tail = after.slice(at + inserted.length);
    if (before.startsWith(head) && before.endsWith(tail)) return true;
  }
  return false;
}

/**
 * True when `after` is what the edit announced by `beforeinput` produces, and
 * so nothing else (such as a page listener that ran in between) changed the
 * value. Edits whose result cannot be predicted, like undo, are not accepted.
 */
function isResultOfUserEdit(edit: PendingEdit, after: string): boolean {
  const { before, selectionStart: start, selectionEnd: end, inputType } = edit;
  const hasSelection = start !== null && end !== null && start <= end && end <= before.length;
  if (inputType.startsWith("delete")) {
    if (hasSelection && start !== end) {
      return after === before.slice(0, start) + before.slice(end);
    }
    return isRangeReplacement(before, after, "");
  }
  if (inputType.startsWith("insert")) {
    if (edit.data === null) return false;
    if (inputType === "insertText" && hasSelection) {
      return after === before.slice(0, start) + edit.data + before.slice(end);
    }
    return isRangeReplacement(before, after, edit.data);
  }
  return false;
}

/** The text control an input event is about, looking through open shadow roots. */
function editedControl(event: Event): HTMLInputElement | HTMLTextAreaElement | null {
  const target = (typeof event.composedPath === "function" ? event.composedPath()[0] : event.target) as
    | Element
    | null
    | undefined;
  const tag = target?.tagName?.toUpperCase();
  if (tag === "INPUT" || tag === "TEXTAREA") return target as HTMLInputElement | HTMLTextAreaElement;
  return null;
}

export interface AutofillControllerOptions {
  /**
   * Decides whether an input or submit event came from the user. Defaults to
   * `event.isTrusted`; tests replace it because jsdom cannot make trusted events.
   */
  isUserEvent?: (event: Event) => boolean;
}

export class AutofillController {
  private readonly doc: Document;
  private readonly win: Window;
  private readonly ui: ClosedShadowUi;
  private readonly bridge: AutofillBridge;
  private readonly isUserEvent: (event: Event) => boolean;
  private activeAnchor: FillableElement | null = null;
  private boundForms = new WeakSet<HTMLFormElement>();
  private boundInputs = new WeakSet<Element>();
  private lastEditedCredentials = new Map<
    Document | Element,
    { username: string; usernameFromUser: boolean; password: string }
  >();
  /**
   * The value each control last held because the user typed it or Dern filled
   * it. A password is only offered for saving while the control still holds
   * that value, so page script cannot choose what gets saved.
   */
  private userOrDernValues = new WeakMap<Element, string>();
  private pendingEdits = new WeakMap<Element, PendingEdit>();
  /** Card and identity fills waiting for the user's confirmation, by token. */
  private confirmationPlans = new Map<string, CardOrIdentityFillPlan>();

  constructor(
    doc: Document,
    win: Window,
    ui: ClosedShadowUi,
    bridge: AutofillBridge,
    options?: AutofillControllerOptions
  ) {
    this.doc = doc;
    this.win = win;
    this.ui = ui;
    this.bridge = bridge;
    this.isUserEvent = options?.isUserEvent ?? ((event) => event.isTrusted === true);
    this.listenForUserEdits();
  }

  /**
   * Records what the user types, before any page script sees the edit.
   *
   * The content script runs at document_start, so these capturing listeners on
   * the window are the first to run for every input event. A page listener that
   * runs later on the user's real keystroke can still rewrite the field, so the
   * value is only recorded when it is exactly what the edit announced by
   * `beforeinput` produces from the value recorded before it. Values set by
   * script (`el.value = ...`, `execCommand`, which fires no `beforeinput`) are
   * never recorded.
   */
  private listenForUserEdits(): void {
    this.win.addEventListener(
      "beforeinput",
      (event) => {
        if (!this.isUserEvent(event)) return;
        const el = editedControl(event);
        if (!el) return;
        const selection = selectionOf(el);
        const edit: PendingEdit = {
          before: el.value,
          selectionStart: selection.start,
          selectionEnd: selection.end,
          inputType: (event as InputEvent).inputType ?? "",
          data: insertedText(event as InputEvent, el)
        };
        this.pendingEdits.set(el, edit);
        // The input event follows in the same task; a cancelled edit has none.
        setTimeout(() => {
          if (this.pendingEdits.get(el) === edit) this.pendingEdits.delete(el);
        }, 0);
      },
      true
    );
    this.win.addEventListener(
      "input",
      (event) => {
        const el = editedControl(event);
        if (!el) return;
        const edit = this.pendingEdits.get(el);
        this.pendingEdits.delete(el);
        if (!edit || !this.isUserEvent(event)) return;
        const recorded = this.userOrDernValues.get(el) ?? "";
        if (edit.before === recorded && isResultOfUserEdit(edit, el.value)) {
          this.userOrDernValues.set(el, el.value);
        } else {
          this.userOrDernValues.delete(el);
        }
      },
      true
    );
  }

  private fillControl(el: FillableElement, value: string): void {
    setControlValueSafely(el, value, this.win);
    this.userOrDernValues.set(el, value);
  }

  private holdsUserOrDernValue(el: FillableElement): boolean {
    return this.userOrDernValues.get(el) === el.value;
  }

  /**
   * Scans form inputs in the current frame ONLY. Never touches cross-origin
   * frames, and NEVER injects credentials automatically on load!
   */
  scanFrame(): ClassifiedField[] {
    const pageUrl = this.win.location?.href ?? "";
    if (!parseStrictPageOrigin(pageUrl)) {
      this.ui.destroyAll();
      return [];
    }

    const controls = Array.from(this.doc.querySelectorAll("input, select, textarea"));
    const classified: ClassifiedField[] = [];
    for (const raw of controls) {
      const el = raw as FillableElement;
      const kind = classifyField(el);
      if (!kind) continue;
      classified.push({ element: el, kind });
      this.bindElementListeners(el);
    }

    const forms = Array.from(this.doc.querySelectorAll("form"));
    for (const form of forms) {
      this.bindFormSubmitListener(form);
    }

    return classified;
  }

  private getScopeElements(anchor: FillableElement): FillableElement[] {
    const form = anchor.form;
    if (form) {
      return Array.from(form.querySelectorAll("input, select, textarea")) as FillableElement[];
    }
    return Array.from(this.doc.querySelectorAll("input, select, textarea")) as FillableElement[];
  }

  private bindElementListeners(el: FillableElement): void {
    if (this.boundInputs.has(el)) return;
    this.boundInputs.add(el);

    el.addEventListener("focus", () => {
      void this.handleFieldFocus(el);
    });
    el.addEventListener("input", (event) => {
      if (!this.isUserEvent(event)) return;
      this.trackCredentialInput(el);
    });
  }

  private trackCredentialInput(el: FillableElement): void {
    const kind = classifyField(el);
    if (kind !== "password" && kind !== "newPassword" && kind !== "username") return;
    const scope = this.getScopeElements(el);
    let username = "";
    let usernameFromUser = true;
    let password = "";
    for (const ctrl of scope) {
      const k = classifyField(ctrl);
      if ((k === "username" || k === "idEmail") && !username && ctrl.value.trim()) {
        username = ctrl.value.trim();
        usernameFromUser = this.holdsUserOrDernValue(ctrl);
      }
      if ((k === "password" || k === "newPassword") && !password && ctrl.value && this.holdsUserOrDernValue(ctrl)) {
        password = ctrl.value;
      }
    }
    if (password.length > 0) {
      const key = el.form ?? this.doc.body;
      this.lastEditedCredentials.set(key, { username, usernameFromUser, password });
    }
  }

  private bindFormSubmitListener(form: HTMLFormElement): void {
    if (this.boundForms.has(form)) return;
    this.boundForms.add(form);

    form.addEventListener("submit", (event) => {
      // A script-dispatched submit is not the user signing in.
      if (!this.isUserEvent(event)) return;
      void this.handleCredentialSubmission(form);
    });
  }

  async handleCredentialSubmission(container: HTMLFormElement | Document): Promise<void> {
    const pageUrl = this.win.location?.href ?? "";
    if (!parseStrictPageOrigin(pageUrl)) return;

    const controls = Array.from(container.querySelectorAll("input")) as HTMLInputElement[];
    let username = "";
    let usernameFromUser = true;
    let password = "";
    for (const ctrl of controls) {
      const k = classifyField(ctrl);
      if ((k === "username" || k === "idEmail") && !username && ctrl.value.trim()) {
        username = ctrl.value.trim();
        usernameFromUser = this.holdsUserOrDernValue(ctrl);
      }
      // Only a password the user typed or Dern filled may be saved; a value the
      // page wrote into the field is ignored.
      if ((k === "password" || k === "newPassword") && !password && ctrl.value && this.holdsUserOrDernValue(ctrl)) {
        password = ctrl.value;
      }
    }
    if (!password) {
      const tracked = this.lastEditedCredentials.get(container);
      if (tracked) {
        if (!username) {
          username = tracked.username;
          usernameFromUser = tracked.usernameFromUser;
        }
        password = tracked.password;
      }
    }
    if (!password) return;

    if (!this.canShowInFramePrompt()) return;
    await this.bridge.stageCredentialSave(pageUrl, username, password, usernameFromUser);
    const preview = await this.bridge.getPendingSave(pageUrl);
    if (preview && this.canShowInFramePrompt()) {
      this.ui.showSaveBanner({
        preview,
        onSave: (choice) => {
          void this.bridge
            .commitPendingSave(pageUrl, choice.targetVault, choice.mode, choice.customName)
            .then(() => {
              this.ui.showToast("Saved login to Dern");
            })
            .catch((err) => {
              this.ui.showToast(`Save failed: ${err instanceof Error ? err.message : String(err)}`);
            });
        },
        onDismiss: () => {
          void this.bridge.dismissPendingSave().catch(() => undefined);
        }
      });
    }
  }

  async handleFieldFocus(el: FillableElement): Promise<void> {
    const pageUrl = this.win.location?.href ?? "";
    if (!parseStrictPageOrigin(pageUrl)) return;
    if (!this.canShowInFramePrompt()) {
      this.ui.hideFieldIcon();
      return;
    }
    if (!isElementFillableAndVisible(el, this.win)) {
      this.ui.hideFieldIcon();
      return;
    }
    const prefs = await this.bridge.getPrefs().catch(() => ({ autoCopyTotp: true, showInlineIcons: true }));
    if (!prefs.showInlineIcons) {
      this.ui.hideFieldIcon();
      return;
    }

    this.activeAnchor = el;
    this.ui.showFieldIcon(el, (anchorEl) => {
      void this.openSuggestionsForAnchor(anchorEl as FillableElement);
    });
  }

  async openSuggestionsForAnchor(anchor: FillableElement): Promise<void> {
    const pageUrl = this.win.location?.href ?? "";
    const parsed = parseStrictPageOrigin(pageUrl);
    if (!parsed) return;
    if (!this.canShowInFramePrompt()) return;
    if (!isElementFillableAndVisible(anchor, this.win)) return;

    const kind = classifyField(anchor);
    const includeCardsAndIdentities = Boolean(
      kind && (kind.startsWith("cc") || kind.startsWith("id"))
    );
    const showGenerator = kind === "newPassword" || kind === "confirmPassword";

    const res = await this.bridge.getFrameMatches(pageUrl, includeCardsAndIdentities);
    this.ui.showDropdown({
      anchor,
      origin: res.origin ?? parsed.origin,
      locked: res.locked,
      pairingRequired: res.pairingRequired,
      idnWarning: res.idnWarning,
      matches: res.matches,
      showGenerator,
      callbacks: {
        generatePassword: () => generatePassword(),
        onSelectItem: (summary) => {
          void this.fillFromUserSelection(anchor, summary);
        },
        onUseGeneratedPassword: (pw) => {
          this.fillGeneratedPassword(anchor, pw);
        },
        onFillAndSaveGenerated: (pw) => this.fillAndStageSaveGenerated(anchor, pw)
      }
    });
  }

  fillGeneratedPassword(
    anchor: FillableElement | null,
    password: string,
    opts?: { includeAnchor?: boolean }
  ): number {
    const pageUrl = this.win.location?.href ?? "";
    if (!parseStrictPageOrigin(pageUrl)) return 0;

    const scope =
      anchor && anchor.isConnected
        ? this.getScopeElements(anchor)
        : (Array.from(this.doc.querySelectorAll("input, select, textarea")) as FillableElement[]);

    const hasNewOrConfirm = scope.some((ctrl) => {
      const k = classifyField(ctrl);
      return (k === "newPassword" || k === "confirmPassword") && isElementFillableAndVisible(ctrl, this.win);
    });
    const includeAnchor = opts?.includeAnchor ?? true;

    let filledCount = 0;
    let firstFilled: FillableElement | null = null;
    for (const ctrl of scope) {
      const k = classifyField(ctrl);
      const shouldFill =
        k === "newPassword" ||
        k === "confirmPassword" ||
        (!hasNewOrConfirm && k === "password") ||
        (includeAnchor && anchor !== null && ctrl === anchor);
      if (shouldFill && isElementFillableAndVisible(ctrl, this.win)) {
        this.fillControl(ctrl, password);
        filledCount += 1;
        if (!firstFilled) firstFilled = ctrl;
      }
    }
    if (firstFilled) {
      this.trackCredentialInput(firstFilled);
    } else if (anchor) {
      this.trackCredentialInput(anchor);
    }
    return filledCount;
  }

  async fillAndStageSaveGenerated(
    anchor: FillableElement,
    password: string
  ): Promise<{ filledCount: number; bannerShown: boolean }> {
    const pageUrl = this.win.location?.href ?? "";
    if (!parseStrictPageOrigin(pageUrl) || !password) {
      return { filledCount: 0, bannerShown: false };
    }

    const filledCount = this.fillGeneratedPassword(anchor, password);
    const scope = this.getScopeElements(anchor);
    let username = "";
    let usernameFromUser = true;
    for (const ctrl of scope) {
      const k = classifyField(ctrl);
      if ((k === "username" || k === "idEmail") && ctrl.value.trim()) {
        username = ctrl.value.trim();
        usernameFromUser = this.holdsUserOrDernValue(ctrl);
        break;
      }
    }
    if (!username) {
      const tracked = this.lastEditedCredentials.get(anchor.form ?? this.doc.body);
      username = tracked?.username ?? "";
      usernameFromUser = tracked?.usernameFromUser ?? true;
    }

    if (!this.canShowInFramePrompt()) {
      return { filledCount, bannerShown: false };
    }

    await this.bridge.stageCredentialSave(pageUrl, username, password, usernameFromUser);
    const preview = await this.bridge.getPendingSave(pageUrl).catch(() => null);
    if (!preview) {
      return { filledCount, bannerShown: false };
    }

    this.ui.showSaveBanner({
      preview,
      onSave: (choice) => {
        void this.bridge
          .commitPendingSave(pageUrl, choice.targetVault, choice.mode, choice.customName)
          .then(() => {
            this.ui.showToast("Saved login to Dern");
          })
          .catch((err) => {
            this.ui.showToast(`Save failed: ${err instanceof Error ? err.message : String(err)}`);
          });
      },
      onDismiss: () => {
        void this.bridge.dismissPendingSave().catch(() => undefined);
      }
    });
    return { filledCount, bannerShown: true };
  }

  async fillFromUserSelection(
    anchor: FillableElement,
    summary: ExtensionMatchSummary
  ): Promise<{ filledFields: string[]; totpCopied: boolean }> {
    const pageUrl = this.win.location?.href ?? "";
    if (!parseStrictPageOrigin(pageUrl)) {
      throw new Error("Refused to autofill on non-HTTPS / invalid origin");
    }
    if (summary.kind === "#CreditCard" || summary.kind === "#Identity") {
      await this.requestCardOrIdentityFill(anchor, summary);
      return { filledFields: [], totpCopied: false };
    }
    const item = await this.bridge.getItemForFill(summary.vault, summary.itemId, pageUrl);
    return this.performFillWithItem(anchor, item);
  }

  /**
   * Starts filling a card or identity: works out which visible fields it would
   * fill and asks the user to approve exactly those in Dern's confirmation page.
   * Nothing is released or filled until `completeConfirmedFill`.
   */
  async requestCardOrIdentityFill(
    anchor: FillableElement | null,
    summary: Pick<ExtensionMatchSummary, "vault" | "itemId" | "kind">
  ): Promise<string | null> {
    const pageUrl = this.win.location?.href ?? "";
    if (!parseStrictPageOrigin(pageUrl)) {
      throw new Error("Refused to autofill on non-HTTPS / invalid origin");
    }
    const kinds = summary.kind === "#CreditCard" ? CARD_FIELD_KINDS : IDENTITY_FIELD_KINDS;
    const scope =
      anchor && anchor.isConnected
        ? this.getScopeElements(anchor)
        : (Array.from(this.doc.querySelectorAll("input, select, textarea")) as FillableElement[]);
    const controls = new Map<Element, ClassifiedFieldKind>();
    const labels: string[] = [];
    for (const ctrl of scope) {
      const kind = classifyField(ctrl);
      if (!kind || !kinds.has(kind) || !isElementFillableAndVisible(ctrl, this.win)) continue;
      controls.set(ctrl, kind);
      const label = FIELD_LABELS[kind];
      if (label && !labels.includes(label)) labels.push(label);
    }
    if (controls.size === 0) {
      this.ui.showToast("Dern found no fields to fill here");
      return null;
    }
    const { token } = await this.bridge.requestCardOrIdentityFill(pageUrl, summary.vault, summary.itemId, labels);
    this.confirmationPlans.clear();
    this.confirmationPlans.set(token, { anchor, vault: summary.vault, itemId: summary.itemId, controls });
    return token;
  }

  /**
   * Finishes a card or identity fill the user approved: collects the item with
   * the approval and fills only the fields that were listed to the user.
   */
  async completeConfirmedFill(token: string): Promise<{ filledFields: string[]; totpCopied: boolean }> {
    const plan = this.confirmationPlans.get(token);
    this.confirmationPlans.delete(token);
    if (!plan) return { filledFields: [], totpCopied: false };
    const pageUrl = this.win.location?.href ?? "";
    if (!parseStrictPageOrigin(pageUrl)) {
      throw new Error("Refused to autofill on non-HTTPS / invalid origin");
    }
    const item = await this.bridge.getItemForFill(plan.vault, plan.itemId, pageUrl, token);
    return this.performFillWithItem(plan.anchor, item, null, { controls: plan.controls });
  }

  /**
   * Fills `item` into the anchor's form. A card or identity is only filled into
   * `options.controls`, the fields the user approved; without them it fills
   * nothing, so a page cannot receive fields the user was not shown.
   */
  async performFillWithItem(
    anchor: FillableElement | null,
    item: ItemDetail,
    preloadedTotp?: TotpResult | null,
    options?: { controls?: ReadonlyMap<Element, ClassifiedFieldKind> }
  ): Promise<{ filledFields: string[]; totpCopied: boolean }> {
    const pageUrl = this.win.location?.href ?? "";
    if (!parseStrictPageOrigin(pageUrl)) {
      throw new Error("Refused to autofill on invalid origin");
    }

    const scope = anchor
      ? this.getScopeElements(anchor)
      : (Array.from(this.doc.querySelectorAll("input, select, textarea")) as FillableElement[]);

    const filledFields: string[] = [];
    let hasVisibleTotpInput = false;

    for (const ctrl of scope) {
      const k = classifyField(ctrl);
      if (!k) continue;
      if (k === "totp" && isElementFillableAndVisible(ctrl, this.win)) {
        hasVisibleTotpInput = true;
      }
    }

    let liveTotp: TotpResult | null = preloadedTotp ?? null;
    const itemHasTotp = Boolean(
      item.fields.totp?.trim() ||
        item.sections.some((sec) => sec.fields.some((f) => f.kind === "totp" && f.value.trim()))
    );

    if (item.kind === "#Login" && itemHasTotp && !liveTotp) {
      try {
        liveTotp = await this.bridge.getTotpForFill(item.vault, item.itemId, pageUrl);
      } catch {
        liveTotp = null;
      }
    }

    const isCardOrIdentity = item.kind === "#CreditCard" || item.kind === "#Identity";
    for (const ctrl of scope) {
      const k = classifyField(ctrl);
      if (!k) continue;
      const approvedKind = isCardOrIdentity ? options?.controls?.get(ctrl) : undefined;
      if (isCardOrIdentity && (!approvedKind || k !== approvedKind)) continue;
      // CRITICAL: Re-check computed visibility immediately before writing any value!
      if (!isElementFillableAndVisible(ctrl, this.win)) {
        continue;
      }

      if (item.kind === "#Login") {
        if (k === "username" || k === "idEmail") {
          const val = item.fields.username ?? item.fields.email ?? "";
          if (val) {
            this.fillControl(ctrl, val);
            filledFields.push(k);
          }
        } else if (k === "password" || k === "newPassword") {
          const val = item.fields.password ?? "";
          if (val) {
            this.fillControl(ctrl, val);
            filledFields.push(k);
          }
        } else if (k === "totp" && liveTotp?.code) {
          this.fillControl(ctrl, liveTotp.code);
          filledFields.push("totp");
        }
      } else if (item.kind === "#CreditCard") {
        const exp = item.fields.expiry ? parseExpiry(item.fields.expiry) : null;
        if (k === "ccName" && item.fields.holder) {
          this.fillControl(ctrl, item.fields.holder);
          filledFields.push("ccName");
        } else if (k === "ccNumber" && item.fields.number) {
          this.fillControl(ctrl, item.fields.number);
          filledFields.push("ccNumber");
        } else if (k === "ccCsc" && item.fields.cvc) {
          this.fillControl(ctrl, item.fields.cvc);
          filledFields.push("ccCsc");
        } else if (k === "ccExp" && item.fields.expiry) {
          this.fillControl(ctrl, item.fields.expiry);
          filledFields.push("ccExp");
        } else if (k === "ccExpMonth" && exp) {
          this.fillControl(ctrl, exp.mm);
          filledFields.push("ccExpMonth");
        } else if (k === "ccExpYear" && exp) {
          const maxLen = ctrl.getAttribute("maxlength");
          const yearVal = maxLen === "2" ? exp.yy : exp.yyyy;
          this.fillControl(ctrl, yearVal);
          filledFields.push("ccExpYear");
        }
      } else if (item.kind === "#Identity") {
        const full = [item.fields.firstName, item.fields.middleName, item.fields.lastName]
          .filter(Boolean)
          .join(" ");
        const map: Partial<Record<ClassifiedFieldKind, string | undefined>> = {
          idFirstName: item.fields.firstName,
          idMiddleName: item.fields.middleName,
          idLastName: item.fields.lastName,
          idFullName: full || undefined,
          idEmail: item.fields.email,
          username: item.fields.username ?? item.fields.email,
          idPhone: item.fields.phone,
          idStreet: item.fields.street,
          idCity: item.fields.city,
          idRegion: item.fields.region,
          idPostalCode: item.fields.postalCode,
          idCountry: item.fields.country,
          idCompany: item.fields.company,
          idBirthDate: item.fields.birthDate
        };
        const val = map[k];
        if (val) {
          this.fillControl(ctrl, val);
          filledFields.push(k);
        }
      }
    }

    let totpCopied = false;
    if (item.kind === "#Login" && liveTotp?.code && !hasVisibleTotpInput) {
      const prefs = await this.bridge.getPrefs().catch(() => ({ autoCopyTotp: true, showInlineIcons: true }));
      if (prefs.autoCopyTotp) {
        try {
          if (this.bridge.copyToClipboard) {
            await this.bridge.copyToClipboard(liveTotp.code);
          } else if (this.win.navigator?.clipboard?.writeText) {
            await this.win.navigator.clipboard.writeText(liveTotp.code);
          }
          totpCopied = true;
          this.ui.showToast(`TOTP copied (${liveTotp.remaining}s remaining)`);
        } catch {
          totpCopied = false;
        }
      }
    }

    return { filledFields, totpCopied };
  }

  async checkAndPromptPendingSaveOnLoad(): Promise<void> {
    const pageUrl = this.win.location?.href ?? "";
    if (!parseStrictPageOrigin(pageUrl)) return;
    if (!this.canShowInFramePrompt()) return;
    const preview = await this.bridge.getPendingSave(pageUrl).catch(() => null);
    if (!preview || !this.canShowInFramePrompt()) return;
    this.ui.showSaveBanner({
      preview,
      onSave: (choice) => {
        void this.bridge
          .commitPendingSave(pageUrl, choice.targetVault, choice.mode, choice.customName)
          .then(() => {
            this.ui.showToast("Saved login to Dern");
          })
          .catch((err) => {
            this.ui.showToast(`Save failed: ${err instanceof Error ? err.message : String(err)}`);
          });
      },
      onDismiss: () => {
        void this.bridge.dismissPendingSave().catch(() => undefined);
      }
    });
  }

  getActiveAnchor(): FillableElement | null {
    return this.activeAnchor;
  }

  private canShowInFramePrompt(): boolean {
    return this.win.top === this.win || browserReportsVisibility(this.win);
  }
}
