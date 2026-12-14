import {
  DEFAULT_API_TOKEN_OPTIONS,
  DEFAULT_PASSPHRASE_OPTIONS,
  DEFAULT_PASSWORD_OPTIONS,
  DEFAULT_PIN_OPTIONS,
  generateSecret,
  type ApiTokenFormat,
  type ApiTokenOptions,
  type GeneratorPreset,
  type PassphraseOptions,
  type PasswordGeneratorOptions,
  type PinOptions,
  type WordCase
} from "../shared/passwordGen.js";
import type {
  ExtensionMatchSummary,
  PasskeyOptionSummary,
  PendingSavePreview
} from "../shared/protocol.js";
import { lockHost, PresentationGuard } from "./presentation.js";

export interface UserGestureCheckOptions {
  requireTrustedEvent?: boolean;
  /**
   * Only act on a click when the Dern UI was visibly presented and
   * unobstructed (see `PresentationGuard`). Defaults to `requireTrustedEvent`.
   */
  requirePresentedUi?: boolean;
  /** How long the UI must be presented before a click counts. */
  minimumVisibleMs?: number;
  now?: () => number;
}

export function isValidUserGesture(event: Event | null | undefined, requireTrusted = true): boolean {
  if (!event) return false;
  return requireTrusted ? event.isTrusted === true : true;
}

const SHADOW_STYLES = `
:host {
  all: initial;
  font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  color: #f4f4f5;
  box-sizing: border-box;
}
*, *::before, *::after {
  box-sizing: border-box;
}
.dern-icon-btn {
  position: fixed;
  z-index: 2147483645;
  width: 24px;
  height: 24px;
  border-radius: 6px;
  border: 1px solid rgba(255, 255, 255, 0.16);
  background: #18181b;
  color: #38bdf8;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  padding: 0;
  box-shadow: 0 2px 8px rgba(0, 0, 0, 0.28);
  transition: transform 0.1s ease, background 0.15s ease;
}
.dern-icon-btn:hover {
  background: #27272a;
  transform: scale(1.05);
}
.dern-card {
  position: fixed;
  z-index: 2147483646;
  width: 320px;
  max-width: calc(100vw - 16px);
  background: #111318;
  color: #f4f4f5;
  border: 1px solid #27272a;
  border-radius: 12px;
  box-shadow: 0 16px 40px rgba(0, 0, 0, 0.55);
  overflow: hidden;
  font-size: 13px;
  line-height: 1.4;
}
.dern-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 10px 12px;
  background: #181b22;
  border-bottom: 1px solid #27272a;
}
.dern-brand {
  display: flex;
  align-items: center;
  gap: 8px;
  font-weight: 600;
  font-size: 13px;
  color: #f4f4f5;
}
.dern-origin {
  font-size: 11px;
  color: #94a3b8;
  max-width: 190px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.dern-warn {
  background: #451a03;
  color: #fde68a;
  border-bottom: 1px solid #92400e;
  padding: 8px 12px;
  font-size: 11px;
}
.dern-body {
  padding: 8px;
  max-height: 400px;
  overflow-y: auto;
}
.dern-item-btn {
  width: 100%;
  text-align: left;
  background: transparent;
  border: 1px solid transparent;
  border-radius: 8px;
  padding: 8px 10px;
  color: #f4f4f5;
  cursor: pointer;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.dern-item-btn:hover {
  background: #1f2430;
  border-color: #334155;
}
.dern-item-title {
  font-weight: 600;
  font-size: 13px;
}
.dern-item-sub {
  font-size: 11px;
  color: #94a3b8;
}
.dern-badge {
  font-size: 10px;
  padding: 2px 6px;
  border-radius: 999px;
  background: #0c4a6e;
  color: #7dd3fc;
  font-weight: 600;
}
.dern-empty {
  padding: 12px 10px;
  color: #94a3b8;
  font-size: 12px;
  text-align: center;
}
.dern-actions {
  display: flex;
  gap: 8px;
  padding: 10px 12px;
  border-top: 1px solid #27272a;
  background: #161920;
}
.dern-btn {
  flex: 1;
  border: 1px solid #334155;
  background: #1e293b;
  color: #f8fafc;
  border-radius: 8px;
  padding: 7px 10px;
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}
.dern-btn:hover {
  background: #334155;
}
.dern-btn-primary {
  background: #0284c7;
  border-color: #0369a1;
  color: #ffffff;
}
.dern-btn-primary:hover {
  background: #0369a1;
}
.dern-btn-ghost {
  background: transparent;
  border-color: transparent;
  color: #94a3b8;
  flex: 0 0 auto;
  padding: 4px 8px;
}
.dern-banner {
  position: fixed;
  top: 14px;
  right: 14px;
  z-index: 2147483647;
  width: 340px;
  max-width: calc(100vw - 28px);
}
/*
 * The passkey sign-in sheet has one fixed size whatever it shows. Its content
 * hit-tests as the host, so a page probing it with elementFromPoint would
 * otherwise read from its height whether Dern holds the page's credential IDs.
 */
.dern-passkey-get {
  display: flex;
  flex-direction: column;
  height: min(280px, calc(100vh - 28px));
}
.dern-passkey-get .dern-body {
  flex: 1 1 auto;
  min-height: 0;
  max-height: none;
}
.dern-confirmation-frame {
  display: block;
  width: 100%;
  height: 300px;
  border: 0;
  background: #111318;
}
.dern-toast {
  position: fixed;
  bottom: 18px;
  right: 18px;
  z-index: 2147483647;
  background: #111318;
  color: #e2e8f0;
  border: 1px solid #0284c7;
  border-radius: 10px;
  padding: 10px 14px;
  font-size: 12px;
  box-shadow: 0 10px 30px rgba(0, 0, 0, 0.45);
}
.dern-input, .dern-select {
  width: 100%;
  background: #090b0f;
  color: #f4f4f5;
  border: 1px solid #27272a;
  border-radius: 6px;
  padding: 6px 8px;
  font-size: 12px;
  margin-top: 4px;
}
.dern-gen-box {
  background: #0b0d12;
  border: 1px solid #27272a;
  border-radius: 8px;
  padding: 8px 10px;
  margin-top: 6px;
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 12px;
  word-break: break-all;
  color: #38bdf8;
}
.dern-gen-section {
  margin-top: 8px;
  padding-top: 8px;
  border-top: 1px solid #27272a;
}
.dern-preset-row {
  display: grid;
  grid-template-columns: repeat(4, 1fr);
  gap: 4px;
}
.dern-preset-btn {
  border: 1px solid #27272a;
  background: #181b22;
  color: #94a3b8;
  border-radius: 6px;
  padding: 5px 4px;
  font-size: 11px;
  font-weight: 600;
  cursor: pointer;
}
.dern-preset-btn.active {
  background: #0c4a6e;
  border-color: #0284c7;
  color: #e0f2fe;
}
.dern-strength-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-top: 6px;
}
.dern-strength-badge {
  font-size: 10px;
  font-weight: 700;
  padding: 2px 7px;
  border-radius: 999px;
  text-transform: uppercase;
  letter-spacing: 0.04em;
}
.dern-strength-weak {
  background: #450a0a;
  color: #fecaca;
}
.dern-strength-fair {
  background: #451a03;
  color: #fde68a;
}
.dern-strength-good {
  background: #0c4a6e;
  color: #7dd3fc;
}
.dern-strength-strong {
  background: #064e3b;
  color: #6ee7b7;
}
.dern-strength-track {
  flex: 1;
  height: 4px;
  border-radius: 999px;
  background: #1e293b;
  overflow: hidden;
}
.dern-strength-fill {
  height: 100%;
  background: #38bdf8;
  transition: width 0.15s ease;
}
.dern-gen-controls {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin-top: 8px;
  font-size: 11px;
  color: #cbd5e1;
}
.dern-gen-range-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.dern-gen-range-row input[type="range"] {
  flex: 1;
}
.dern-gen-toggles {
  display: flex;
  flex-wrap: wrap;
  gap: 6px 10px;
}
.dern-gen-check {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: 11px;
  cursor: pointer;
}
.dern-gen-inline-grid {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 6px;
}
.dern-gen-actions {
  display: flex;
  gap: 6px;
  margin-top: 8px;
}
`;

export interface DropdownCallbacks {
  onSelectItem: (item: ExtensionMatchSummary) => void;
  onUseGeneratedPassword?: (password: string) => void;
  onFillAndSaveGenerated?: (password: string) => void | Promise<unknown>;
  generatePassword?: () => string;
}

export class ClosedShadowUi {
  private readonly doc: Document;
  private readonly win: Window;
  private readonly requireTrusted: boolean;
  private readonly requirePresentedUi: boolean;
  private readonly minimumVisibleMs?: number;
  private readonly now?: () => number;
  private readonly guards = new Map<HTMLElement, PresentationGuard>();

  // Strictly private closed ShadowRoot references — NEVER exposed on DOM host nodes!
  private iconHost: HTMLElement | null = null;
  private iconShadow: ShadowRoot | null = null;
  private dropdownHost: HTMLElement | null = null;
  private dropdownShadow: ShadowRoot | null = null;
  private bannerHost: HTMLElement | null = null;
  private bannerShadow: ShadowRoot | null = null;
  private passkeyHost: HTMLElement | null = null;
  private passkeyShadow: ShadowRoot | null = null;
  private toastHost: HTMLElement | null = null;
  private toastShadow: ShadowRoot | null = null;
  private confirmationHost: HTMLElement | null = null;
  private confirmationShadow: ShadowRoot | null = null;
  private confirmationToken: string | null = null;
  private toastTimer: ReturnType<typeof setTimeout> | null = null;

  constructor(doc: Document, win: Window, opts?: UserGestureCheckOptions) {
    this.doc = doc;
    this.win = win;
    this.requireTrusted = opts?.requireTrustedEvent ?? true;
    this.requirePresentedUi = opts?.requirePresentedUi ?? this.requireTrusted;
    this.minimumVisibleMs = opts?.minimumVisibleMs;
    this.now = opts?.now;
  }

  /** Starts checking that `host` stays visibly presented while it is shown. */
  private guardPresentation(host: HTMLElement, probe: Element): void {
    if (!this.requirePresentedUi) return;
    const guard = new PresentationGuard(this.doc, this.win, host, () => probe, {
      minimumVisibleMs: this.minimumVisibleMs,
      now: this.now
    });
    this.guards.set(host, guard);
    guard.start();
  }

  private removeHost(host: HTMLElement | null): void {
    if (!host) return;
    this.guards.get(host)?.stop();
    this.guards.delete(host);
    host.remove();
  }

  /**
   * True when a click on Dern UI inside `host` came from the user and the UI
   * was actually visible to them, so a disguised click on hidden or covered
   * Dern UI does nothing.
   */
  private isUserActivation(host: HTMLElement, event: Event): boolean {
    if (!isValidUserGesture(event, this.requireTrusted)) return false;
    if (!this.requirePresentedUi) return true;
    return this.guards.get(host)?.acceptsActivation(event) ?? false;
  }

  private createClosedHost(attrName: string): { host: HTMLElement; shadow: ShadowRoot } {
    const host = this.doc.createElement("dern-ui-portal");
    host.setAttribute(attrName, "1");
    // Inline !important styles outrank page stylesheets, and the top layer
    // paints above page content; the presentation guard detects any change.
    lockHost(host);
    // Attach strictly in closed mode so page scripts cannot inspect or spoof Shadow DOM content
    const shadow = host.attachShadow({ mode: "closed" });
    const style = this.doc.createElement("style");
    style.textContent = SHADOW_STYLES;
    shadow.appendChild(style);
    (this.doc.documentElement ?? this.doc.body).appendChild(host);
    return { host, shadow };
  }

  showFieldIcon(
    anchor: HTMLElement,
    onIconActivate: (anchorEl: HTMLElement) => void
  ): void {
    this.hideFieldIcon();
    const rect = anchor.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return;

    const { host, shadow } = this.createClosedHost("data-dern-icon");
    this.iconHost = host;
    this.iconShadow = shadow;

    const btn = this.doc.createElement("button");
    btn.type = "button";
    btn.className = "dern-icon-btn";
    btn.title = "Dern Password Manager";
    btn.setAttribute("aria-label", "Open Dern autofill suggestions");
    btn.textContent = "D";
    btn.style.top = `${Math.max(4, Math.round(rect.top + (rect.height - 24) / 2))}px`;
    btn.style.left = `${Math.max(4, Math.round(rect.right - 28))}px`;

    btn.addEventListener("mousedown", (e) => {
      e.preventDefault();
    });
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      if (!this.isUserActivation(host, e)) return;
      onIconActivate(anchor);
    });
    shadow.appendChild(btn);
    this.guardPresentation(host, btn);
  }

  hideFieldIcon(): void {
    this.removeHost(this.iconHost);
    this.iconHost = null;
    this.iconShadow = null;
  }

  showDropdown(opts: {
    anchor: HTMLElement;
    origin: string;
    locked: boolean;
    pairingRequired: boolean;
    idnWarning: string | null;
    matches: ExtensionMatchSummary[];
    showGenerator: boolean;
    callbacks: DropdownCallbacks;
  }): void {
    this.hideDropdown();
    const rect = opts.anchor.getBoundingClientRect();
    const { host, shadow } = this.createClosedHost("data-dern-dropdown");
    this.dropdownHost = host;
    this.dropdownShadow = shadow;

    const card = this.doc.createElement("div");
    card.className = "dern-card";
    if (opts.showGenerator) {
      card.style.width = "336px";
    }
    card.addEventListener("click", (e) => e.stopPropagation());
    card.addEventListener("mousedown", (e) => e.stopPropagation());
    const vw = this.win.innerWidth || 1024;
    const vh = this.win.innerHeight || 768;
    const cardW = opts.showGenerator ? 344 : 328;
    const cardH = opts.showGenerator ? 360 : 260;
    const left = Math.min(Math.max(8, Math.round(rect.left)), Math.max(8, vw - cardW));
    const top = Math.min(Math.max(8, Math.round(rect.bottom + 6)), Math.max(8, vh - cardH));
    card.style.left = `${left}px`;
    card.style.top = `${top}px`;

    const header = this.doc.createElement("div");
    header.className = "dern-header";
    const brand = this.doc.createElement("div");
    brand.className = "dern-brand";
    brand.textContent = "Dern";
    const originEl = this.doc.createElement("div");
    originEl.className = "dern-origin";
    originEl.textContent = opts.origin;
    const closeBtn = this.doc.createElement("button");
    closeBtn.type = "button";
    closeBtn.className = "dern-btn dern-btn-ghost";
    closeBtn.textContent = "✕";
    closeBtn.addEventListener("click", () => this.hideDropdown());
    header.append(brand, originEl, closeBtn);
    card.appendChild(header);

    if (opts.idnWarning) {
      const warn = this.doc.createElement("div");
      warn.className = "dern-warn";
      warn.textContent = opts.idnWarning;
      card.appendChild(warn);
    }

    const body = this.doc.createElement("div");
    body.className = "dern-body";

    if (opts.pairingRequired) {
      const msg = this.doc.createElement("div");
      msg.className = "dern-empty";
      msg.textContent = "Browser pairing required — open the Dern popup and confirm the 6-digit SAS code in Dern Desktop.";
      body.appendChild(msg);
    } else if (opts.locked) {
      const msg = this.doc.createElement("div");
      msg.className = "dern-empty";
      msg.textContent = "Dern is locked. Unlock via Dern Desktop or the extension popup to autofill.";
      body.appendChild(msg);
    } else if (opts.matches.length === 0 && !opts.showGenerator) {
      const msg = this.doc.createElement("div");
      msg.className = "dern-empty";
      msg.textContent = `No saved logins matched ${opts.origin}.`;
      body.appendChild(msg);
    } else {
      for (const item of opts.matches) {
        const btn = this.doc.createElement("button");
        btn.type = "button";
        btn.className = "dern-item-btn";
        btn.setAttribute("data-item-id", item.itemId);

        const leftCol = this.doc.createElement("div");
        const title = this.doc.createElement("div");
        title.className = "dern-item-title";
        title.textContent = item.name;
        const sub = this.doc.createElement("div");
        sub.className = "dern-item-sub";
        sub.textContent = `${item.kind.replace("#", "")}${item.hasTotp ? " • TOTP" : ""}`;
        leftCol.append(title, sub);

        const badge = this.doc.createElement("span");
        badge.className = "dern-badge";
        badge.textContent = "Fill";

        btn.append(leftCol, badge);
        btn.addEventListener("click", (e) => {
          e.stopPropagation();
          if (!this.isUserActivation(host, e)) return;
          this.hideDropdown();
          opts.callbacks.onSelectItem(item);
        });
        body.appendChild(btn);
      }
    }

    if (
      opts.showGenerator &&
      !opts.locked &&
      !opts.pairingRequired &&
      (opts.callbacks.onUseGeneratedPassword || opts.callbacks.onFillAndSaveGenerated)
    ) {
      let activePreset: GeneratorPreset = "password";
      const pwOpts: PasswordGeneratorOptions = {
        ...DEFAULT_PASSWORD_OPTIONS,
        excludeAmbiguous: true,
        avoidAmbiguous: true
      };
      const phraseOpts: PassphraseOptions = { ...DEFAULT_PASSPHRASE_OPTIONS };
      const pinOpts: PinOptions = { ...DEFAULT_PIN_OPTIONS };
      const tokenOpts: ApiTokenOptions = { ...DEFAULT_API_TOKEN_OPTIONS };

      let generated = "";

      const genSection = this.doc.createElement("div");
      genSection.className = "dern-gen-section";
      genSection.setAttribute("data-dern-inline-generator", "1");

      const presetRow = this.doc.createElement("div");
      presetRow.className = "dern-preset-row";
      const presets: Array<{ id: GeneratorPreset; label: string }> = [
        { id: "password", label: "Password" },
        { id: "passphrase", label: "Passphrase" },
        { id: "pin", label: "PIN" },
        { id: "apiToken", label: "Token" }
      ];
      const presetButtons = new Map<GeneratorPreset, HTMLButtonElement>();

      const genPreview = this.doc.createElement("div");
      genPreview.className = "dern-gen-box";
      genPreview.setAttribute("data-gen-output", "1");

      const strengthRow = this.doc.createElement("div");
      strengthRow.className = "dern-strength-row";
      const strengthBadge = this.doc.createElement("span");
      strengthBadge.className = "dern-strength-badge";
      strengthBadge.setAttribute("data-gen-strength", "1");
      const strengthTrack = this.doc.createElement("div");
      strengthTrack.className = "dern-strength-track";
      const strengthFill = this.doc.createElement("div");
      strengthFill.className = "dern-strength-fill";
      strengthTrack.appendChild(strengthFill);
      strengthRow.append(strengthBadge, strengthTrack);

      const controlsWrap = this.doc.createElement("div");
      controlsWrap.className = "dern-gen-controls";

      const refreshSecret = (): void => {
        const res =
          activePreset === "password"
            ? generateSecret({ kind: "password", options: pwOpts })
            : activePreset === "passphrase"
              ? generateSecret({ kind: "passphrase", options: phraseOpts })
              : activePreset === "pin"
                ? generateSecret({ kind: "pin", options: pinOpts })
                : generateSecret({ kind: "apiToken", options: tokenOpts });
        generated = res.value;
        genPreview.textContent = generated;
        const bits = Math.round(res.strength.effectiveBits);
        const levelLabel =
          res.strength.level.charAt(0).toUpperCase() + res.strength.level.slice(1);
        strengthBadge.textContent = `${levelLabel} • ${bits} bits`;
        strengthBadge.className = `dern-strength-badge dern-strength-${res.strength.level}`;
        strengthFill.style.width = `${Math.max(8, Math.min(100, res.strength.score))}%`;
      };

      const renderPresetControls = (): void => {
        controlsWrap.replaceChildren();
        for (const [id, b] of presetButtons.entries()) {
          b.classList.toggle("active", id === activePreset);
        }

        if (activePreset === "password") {
          const lenRow = this.doc.createElement("label");
          lenRow.className = "dern-gen-range-row";
          const lenText = this.doc.createElement("span");
          const lenStrong = this.doc.createElement("strong");
          lenStrong.setAttribute("data-gen-length-val", "1");
          lenStrong.textContent = String(pwOpts.length);
          lenText.append("Length: ", lenStrong);
          const lenRange = this.doc.createElement("input");
          lenRange.type = "range";
          lenRange.min = "8";
          lenRange.max = "128";
          lenRange.value = String(pwOpts.length);
          lenRange.setAttribute("data-gen-length", "1");
          lenRange.addEventListener("input", () => {
            pwOpts.length = Number.parseInt(lenRange.value, 10) || 20;
            lenStrong.textContent = String(pwOpts.length);
            refreshSecret();
          });
          lenRow.append(lenText, lenRange);

          const toggles = this.doc.createElement("div");
          toggles.className = "dern-gen-toggles";
          const makeClassCheck = (
            attr: string,
            labelText: string,
            key: "uppercase" | "lowercase" | "digits" | "symbols"
          ): HTMLLabelElement => {
            const lbl = this.doc.createElement("label");
            lbl.className = "dern-gen-check";
            const cb = this.doc.createElement("input");
            cb.type = "checkbox";
            cb.checked = pwOpts[key];
            cb.setAttribute(attr, "1");
            cb.addEventListener("change", () => {
              const nextVal = cb.checked;
              const enabledCount =
                Number(key === "uppercase" ? nextVal : pwOpts.uppercase) +
                Number(key === "lowercase" ? nextVal : pwOpts.lowercase) +
                Number(key === "digits" ? nextVal : pwOpts.digits) +
                Number(key === "symbols" ? nextVal : pwOpts.symbols);
              if (enabledCount === 0) {
                cb.checked = true;
                return;
              }
              pwOpts[key] = nextVal;
              refreshSecret();
            });
            lbl.append(cb, labelText);
            return lbl;
          };
          toggles.append(
            makeClassCheck("data-gen-upper", "A-Z", "uppercase"),
            makeClassCheck("data-gen-lower", "a-z", "lowercase"),
            makeClassCheck("data-gen-digits", "0-9", "digits"),
            makeClassCheck("data-gen-symbols", "!#$", "symbols")
          );

          const ambLabel = this.doc.createElement("label");
          ambLabel.className = "dern-gen-check";
          const ambCb = this.doc.createElement("input");
          ambCb.type = "checkbox";
          ambCb.checked = Boolean(pwOpts.excludeAmbiguous);
          ambCb.setAttribute("data-gen-ambiguous", "1");
          ambCb.addEventListener("change", () => {
            pwOpts.excludeAmbiguous = ambCb.checked;
            pwOpts.avoidAmbiguous = ambCb.checked;
            refreshSecret();
          });
          ambLabel.append(ambCb, "Avoid ambiguous (0/O, 1/l/I)");

          controlsWrap.append(lenRow, toggles, ambLabel);
        } else if (activePreset === "passphrase") {
          const wordsRow = this.doc.createElement("label");
          wordsRow.className = "dern-gen-range-row";
          const wordsText = this.doc.createElement("span");
          const wordsStrong = this.doc.createElement("strong");
          wordsStrong.setAttribute("data-gen-words-val", "1");
          wordsStrong.textContent = String(phraseOpts.words);
          wordsText.append("Words: ", wordsStrong);
          const wordsRange = this.doc.createElement("input");
          wordsRange.type = "range";
          wordsRange.min = "3";
          wordsRange.max = "12";
          wordsRange.value = String(phraseOpts.words);
          wordsRange.setAttribute("data-gen-words", "1");
          wordsRange.addEventListener("input", () => {
            phraseOpts.words = Number.parseInt(wordsRange.value, 10) || 6;
            wordsStrong.textContent = String(phraseOpts.words);
            refreshSecret();
          });
          wordsRow.append(wordsText, wordsRange);

          const grid = this.doc.createElement("div");
          grid.className = "dern-gen-inline-grid";

          const sepSelect = this.doc.createElement("select");
          sepSelect.className = "dern-select";
          sepSelect.setAttribute("data-gen-separator", "1");
          for (const [val, lbl] of [
            ["-", "Hyphen (-)"],
            [".", "Dot (.)"],
            ["_", "Underscore (_)"],
            [" ", "Space ( )"]
          ] as const) {
            const o = this.doc.createElement("option");
            o.value = val;
            o.textContent = lbl;
            if (phraseOpts.separator === val) o.selected = true;
            sepSelect.appendChild(o);
          }
          sepSelect.addEventListener("change", () => {
            phraseOpts.separator = sepSelect.value;
            refreshSecret();
          });

          const caseSelect = this.doc.createElement("select");
          caseSelect.className = "dern-select";
          caseSelect.setAttribute("data-gen-case", "1");
          for (const [val, lbl] of [
            ["lower", "lowercase"],
            ["title", "Title Case"],
            ["upper", "UPPERCASE"],
            ["randomWord", "Random Case"]
          ] as const) {
            const o = this.doc.createElement("option");
            o.value = val;
            o.textContent = lbl;
            if (phraseOpts.case === val) o.selected = true;
            caseSelect.appendChild(o);
          }
          caseSelect.addEventListener("change", () => {
            phraseOpts.case = caseSelect.value as WordCase;
            refreshSecret();
          });
          grid.append(sepSelect, caseSelect);

          const affixes = this.doc.createElement("div");
          affixes.className = "dern-gen-toggles";
          const numLbl = this.doc.createElement("label");
          numLbl.className = "dern-gen-check";
          const numCb = this.doc.createElement("input");
          numCb.type = "checkbox";
          numCb.checked = phraseOpts.includeNumber;
          numCb.setAttribute("data-gen-phrase-number", "1");
          numCb.addEventListener("change", () => {
            phraseOpts.includeNumber = numCb.checked;
            refreshSecret();
          });
          numLbl.append(numCb, "Include digit");

          const symLbl = this.doc.createElement("label");
          symLbl.className = "dern-gen-check";
          const symCb = this.doc.createElement("input");
          symCb.type = "checkbox";
          symCb.checked = phraseOpts.includeSymbol;
          symCb.setAttribute("data-gen-phrase-symbol", "1");
          symCb.addEventListener("change", () => {
            phraseOpts.includeSymbol = symCb.checked;
            refreshSecret();
          });
          symLbl.append(symCb, "Include symbol");
          affixes.append(numLbl, symLbl);

          controlsWrap.append(wordsRow, grid, affixes);
        } else if (activePreset === "pin") {
          const pinRow = this.doc.createElement("label");
          pinRow.className = "dern-gen-range-row";
          const pinText = this.doc.createElement("span");
          const pinStrong = this.doc.createElement("strong");
          pinStrong.setAttribute("data-gen-pin-length-val", "1");
          pinStrong.textContent = String(pinOpts.length);
          pinText.append("Digits: ", pinStrong);
          const pinRange = this.doc.createElement("input");
          pinRange.type = "range";
          pinRange.min = "4";
          pinRange.max = "16";
          pinRange.value = String(pinOpts.length);
          pinRange.setAttribute("data-gen-pin-length", "1");
          pinRange.addEventListener("input", () => {
            pinOpts.length = Number.parseInt(pinRange.value, 10) || 6;
            pinStrong.textContent = String(pinOpts.length);
            refreshSecret();
          });
          pinRow.append(pinText, pinRange);

          const trivLbl = this.doc.createElement("label");
          trivLbl.className = "dern-gen-check";
          const trivCb = this.doc.createElement("input");
          trivCb.type = "checkbox";
          trivCb.checked = pinOpts.avoidTrivial;
          trivCb.setAttribute("data-gen-pin-trivial", "1");
          trivCb.addEventListener("change", () => {
            pinOpts.avoidTrivial = trivCb.checked;
            refreshSecret();
          });
          trivLbl.append(trivCb, "Avoid trivial (0000, 1234, 9876)");

          controlsWrap.append(pinRow, trivLbl);
        } else {
          const fmtSelect = this.doc.createElement("select");
          fmtSelect.className = "dern-select";
          fmtSelect.setAttribute("data-gen-token-format", "1");
          for (const [val, lbl] of [
            ["base64Url", "Base64URL"],
            ["hex", "Hexadecimal"],
            ["uuidV4", "UUID v4"]
          ] as const) {
            const o = this.doc.createElement("option");
            o.value = val;
            o.textContent = lbl;
            if (tokenOpts.format === val) o.selected = true;
            fmtSelect.appendChild(o);
          }

          const bytesRow = this.doc.createElement("label");
          bytesRow.className = "dern-gen-range-row";
          const bytesText = this.doc.createElement("span");
          const bytesStrong = this.doc.createElement("strong");
          bytesStrong.setAttribute("data-gen-token-bytes-val", "1");
          bytesStrong.textContent = String(tokenOpts.byteLen);
          bytesText.append("Bytes: ", bytesStrong);
          const bytesRange = this.doc.createElement("input");
          bytesRange.type = "range";
          bytesRange.min = "16";
          bytesRange.max = "64";
          bytesRange.value = String(tokenOpts.byteLen);
          bytesRange.setAttribute("data-gen-token-bytes", "1");
          bytesRange.addEventListener("input", () => {
            tokenOpts.byteLen = Number.parseInt(bytesRange.value, 10) || 32;
            bytesStrong.textContent = String(tokenOpts.byteLen);
            refreshSecret();
          });
          bytesRow.append(bytesText, bytesRange);
          bytesRow.style.display = tokenOpts.format === "uuidV4" ? "none" : "flex";

          fmtSelect.addEventListener("change", () => {
            tokenOpts.format = fmtSelect.value as ApiTokenFormat;
            bytesRow.style.display = tokenOpts.format === "uuidV4" ? "none" : "flex";
            refreshSecret();
          });

          const prefixInput = this.doc.createElement("input");
          prefixInput.type = "text";
          prefixInput.className = "dern-input";
          prefixInput.maxLength = 32;
          prefixInput.placeholder = "Optional prefix (e.g. dern_)";
          prefixInput.value = tokenOpts.prefix ?? "";
          prefixInput.setAttribute("data-gen-token-prefix", "1");
          prefixInput.addEventListener("input", () => {
            const clean = prefixInput.value.replace(/\s+/g, "").slice(0, 32);
            tokenOpts.prefix = clean.length > 0 ? clean : null;
            refreshSecret();
          });

          controlsWrap.append(fmtSelect, bytesRow, prefixInput);
        }
      };

      for (const p of presets) {
        const btn = this.doc.createElement("button");
        btn.type = "button";
        btn.className = "dern-preset-btn";
        btn.textContent = p.label;
        btn.setAttribute("data-gen-preset", p.id);
        btn.addEventListener("click", (e) => {
          e.stopPropagation();
          if (!isValidUserGesture(e, this.requireTrusted)) return;
          activePreset = p.id;
          renderPresetControls();
          refreshSecret();
        });
        presetButtons.set(p.id, btn);
        presetRow.appendChild(btn);
      }

      const btnRow = this.doc.createElement("div");
      btnRow.className = "dern-gen-actions";

      const useBtn = this.doc.createElement("button");
      useBtn.type = "button";
      useBtn.className = "dern-btn";
      useBtn.textContent = "Use Password";
      useBtn.setAttribute("data-action", "use-generated");
      useBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        if (!this.isUserActivation(host, e)) return;
        this.hideDropdown();
        opts.callbacks.onUseGeneratedPassword?.(generated);
      });

      const fillAndSaveBtn = this.doc.createElement("button");
      fillAndSaveBtn.type = "button";
      fillAndSaveBtn.className = "dern-btn dern-btn-primary";
      fillAndSaveBtn.textContent = "Fill & Save";
      fillAndSaveBtn.setAttribute("data-action", "fill-and-save-generated");
      fillAndSaveBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        if (!this.isUserActivation(host, e)) return;
        this.hideDropdown();
        if (opts.callbacks.onFillAndSaveGenerated) {
          void opts.callbacks.onFillAndSaveGenerated(generated);
        } else {
          opts.callbacks.onUseGeneratedPassword?.(generated);
        }
      });

      const regenBtn = this.doc.createElement("button");
      regenBtn.type = "button";
      regenBtn.className = "dern-btn";
      regenBtn.textContent = "Regenerate";
      regenBtn.setAttribute("data-action", "regenerate");
      regenBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        if (!isValidUserGesture(e, this.requireTrusted)) return;
        refreshSecret();
      });

      btnRow.append(useBtn, fillAndSaveBtn, regenBtn);
      genSection.append(presetRow, genPreview, strengthRow, controlsWrap, btnRow);
      body.appendChild(genSection);

      renderPresetControls();
      refreshSecret();
    }

    card.appendChild(body);
    shadow.appendChild(card);
    this.guardPresentation(host, card);
  }

  hideDropdown(): void {
    this.removeHost(this.dropdownHost);
    this.dropdownHost = null;
    this.dropdownShadow = null;
  }

  showSaveBanner(opts: {
    preview: PendingSavePreview;
    onSave: (choice: { targetVault: string; mode: "update" | "create"; customName?: string }) => void;
    onDismiss: () => void;
  }): void {
    this.hideSaveBanner();
    const { host, shadow } = this.createClosedHost("data-dern-save-banner");
    this.bannerHost = host;
    this.bannerShadow = shadow;

    const card = this.doc.createElement("div");
    card.className = "dern-card dern-banner";

    const header = this.doc.createElement("div");
    header.className = "dern-header";
    const title = this.doc.createElement("div");
    title.className = "dern-brand";
    title.textContent = opts.preview.existingMatch
      ? `Update "${opts.preview.existingMatch.name}"?`
      : `Save login for ${new URL(opts.preview.origin).hostname}?`;
    const closeBtn = this.doc.createElement("button");
    closeBtn.type = "button";
    closeBtn.className = "dern-btn dern-btn-ghost";
    closeBtn.textContent = "✕";
    closeBtn.addEventListener("click", () => {
      this.hideSaveBanner();
      opts.onDismiss();
    });
    header.append(title, closeBtn);
    card.appendChild(header);

    const body = this.doc.createElement("div");
    body.className = "dern-body";

    const userRow = this.doc.createElement("div");
    userRow.className = "dern-item-sub";
    userRow.textContent = opts.preview.username
      ? `Username: ${opts.preview.username}`
      : "Username: (none)";
    body.appendChild(userRow);

    if (opts.preview.existingMatch) {
      const preserved: string[] = [];
      if (opts.preview.existingMatch.hasTotp) preserved.push("TOTP");
      if (opts.preview.existingMatch.hasNotes) preserved.push("notes");
      if (opts.preview.existingMatch.sectionCount > 0) preserved.push("custom sections");
      if (preserved.length > 0) {
        const note = this.doc.createElement("div");
        note.className = "dern-item-sub";
        note.style.marginTop = "6px";
        note.style.color = "#7dd3fc";
        note.textContent = `Non-destructive merge preserves ${preserved.join(", ")}.`;
        body.appendChild(note);
      }
    }

    const vaultSelect = this.doc.createElement("select");
    vaultSelect.className = "dern-select";
    for (const v of opts.preview.writableVaults) {
      const opt = this.doc.createElement("option");
      opt.value = v.vault;
      opt.textContent = v.name;
      if (opts.preview.existingMatch && v.vault === opts.preview.existingMatch.vault) {
        opt.selected = true;
      }
      vaultSelect.appendChild(opt);
    }
    if (opts.preview.writableVaults.length > 0) {
      body.appendChild(vaultSelect);
    }

    const nameInput = this.doc.createElement("input");
    nameInput.className = "dern-input";
    nameInput.placeholder = "Item name (optional for new item)";
    if (!opts.preview.existingMatch) {
      body.appendChild(nameInput);
    }

    card.appendChild(body);

    const actions = this.doc.createElement("div");
    actions.className = "dern-actions";

    if (opts.preview.existingMatch) {
      const updateBtn = this.doc.createElement("button");
      updateBtn.type = "button";
      updateBtn.className = "dern-btn dern-btn-primary";
      updateBtn.textContent = "Update Existing";
      updateBtn.addEventListener("click", (e) => {
        if (!this.isUserActivation(host, e)) return;
        this.hideSaveBanner();
        opts.onSave({
          targetVault: opts.preview.existingMatch!.vault,
          mode: "update"
        });
      });

      const saveNewBtn = this.doc.createElement("button");
      saveNewBtn.type = "button";
      saveNewBtn.className = "dern-btn";
      saveNewBtn.textContent = "Save New";
      saveNewBtn.addEventListener("click", (e) => {
        if (!this.isUserActivation(host, e)) return;
        const vault = vaultSelect.value || opts.preview.writableVaults[0]?.vault || "";
        this.hideSaveBanner();
        opts.onSave({ targetVault: vault, mode: "create" });
      });
      actions.append(updateBtn, saveNewBtn);
    } else {
      const saveBtn = this.doc.createElement("button");
      saveBtn.type = "button";
      saveBtn.className = "dern-btn dern-btn-primary";
      saveBtn.textContent = "Save to Dern";
      saveBtn.addEventListener("click", (e) => {
        if (!this.isUserActivation(host, e)) return;
        const vault = vaultSelect.value || opts.preview.writableVaults[0]?.vault || "";
        const customName = nameInput.value.trim() || undefined;
        this.hideSaveBanner();
        opts.onSave({ targetVault: vault, mode: "create", customName });
      });

      const dismissBtn = this.doc.createElement("button");
      dismissBtn.type = "button";
      dismissBtn.className = "dern-btn";
      dismissBtn.textContent = "Not Now";
      dismissBtn.addEventListener("click", () => {
        this.hideSaveBanner();
        opts.onDismiss();
      });
      actions.append(saveBtn, dismissBtn);
    }

    card.appendChild(actions);
    shadow.appendChild(card);
    this.guardPresentation(host, card);
  }

  hideSaveBanner(): void {
    this.removeHost(this.bannerHost);
    this.bannerHost = null;
    this.bannerShadow = null;
  }

  showPasskeyCreateSheet(opts: {
    rpId: string;
    origin: string;
    userName: string;
    locked: boolean;
    onApproveDern: () => void;
    onHardwareFallback: () => void;
    onCancel: () => void;
  }): void {
    this.hidePasskeySheet();
    const { host, shadow } = this.createClosedHost("data-dern-passkey");
    this.passkeyHost = host;
    this.passkeyShadow = shadow;

    const card = this.doc.createElement("div");
    card.className = "dern-card dern-banner";

    const header = this.doc.createElement("div");
    header.className = "dern-header";
    const title = this.doc.createElement("div");
    title.className = "dern-brand";
    title.textContent = "Save Passkey in Dern";
    const closeBtn = this.doc.createElement("button");
    closeBtn.type = "button";
    closeBtn.className = "dern-btn dern-btn-ghost";
    closeBtn.textContent = "✕";
    closeBtn.addEventListener("click", () => {
      this.hidePasskeySheet();
      opts.onCancel();
    });
    header.append(title, closeBtn);
    card.appendChild(header);

    const body = this.doc.createElement("div");
    body.className = "dern-body";
    const info = this.doc.createElement("div");
    info.className = "dern-item-sub";
    info.textContent = `Relying Party: ${opts.rpId} (${opts.origin}) • Account: ${opts.userName}`;
    body.appendChild(info);
    if (opts.locked) {
      const lockMsg = this.doc.createElement("div");
      lockMsg.className = "dern-warn";
      lockMsg.style.marginTop = "8px";
      lockMsg.textContent = "Dern vault is locked — unlock Dern or use your hardware/device passkey.";
      body.appendChild(lockMsg);
    }
    card.appendChild(body);

    const actions = this.doc.createElement("div");
    actions.className = "dern-actions";
    if (!opts.locked) {
      const saveBtn = this.doc.createElement("button");
      saveBtn.type = "button";
      saveBtn.className = "dern-btn dern-btn-primary";
      saveBtn.setAttribute("data-action", "dern-passkey-create");
      saveBtn.textContent = "Save Passkey (UV=1)";
      saveBtn.addEventListener("click", (e) => {
        if (!this.isUserActivation(host, e)) return;
        this.hidePasskeySheet();
        opts.onApproveDern();
      });
      actions.appendChild(saveBtn);
    }

    const hwBtn = this.doc.createElement("button");
    hwBtn.type = "button";
    hwBtn.className = "dern-btn";
    hwBtn.setAttribute("data-action", "hardware-passkey-fallback");
    hwBtn.textContent = "Use hardware / device passkey";
    hwBtn.addEventListener("click", (e) => {
      if (!isValidUserGesture(e, this.requireTrusted)) return;
      this.hidePasskeySheet();
      opts.onHardwareFallback();
    });
    actions.appendChild(hwBtn);
    card.appendChild(actions);
    shadow.appendChild(card);
    this.guardPresentation(host, card);
  }

  showPasskeyGetSheet(opts: {
    rpId: string;
    origin: string;
    options: PasskeyOptionSummary[];
    locked: boolean;
    onSelectPasskey: (option: PasskeyOptionSummary) => void;
    onHardwareFallback: () => void;
    onCancel: () => void;
  }): void {
    this.hidePasskeySheet();
    const { host, shadow } = this.createClosedHost("data-dern-passkey");
    this.passkeyHost = host;
    this.passkeyShadow = shadow;

    const card = this.doc.createElement("div");
    // Fixed size: the outline must not depend on which passkeys Dern holds.
    card.className = "dern-card dern-banner dern-passkey-get";

    const header = this.doc.createElement("div");
    header.className = "dern-header";
    const title = this.doc.createElement("div");
    title.className = "dern-brand";
    title.textContent = `Sign in to ${opts.rpId}`;
    const closeBtn = this.doc.createElement("button");
    closeBtn.type = "button";
    closeBtn.className = "dern-btn dern-btn-ghost";
    closeBtn.textContent = "✕";
    closeBtn.addEventListener("click", () => {
      this.hidePasskeySheet();
      opts.onCancel();
    });
    header.append(title, closeBtn);
    card.appendChild(header);

    const body = this.doc.createElement("div");
    body.className = "dern-body";
    const originLine = this.doc.createElement("div");
    originLine.className = "dern-item-sub";
    originLine.style.marginBottom = "6px";
    originLine.textContent = `Verified origin: ${opts.origin}`;
    body.appendChild(originLine);

    if (opts.locked) {
      const lockMsg = this.doc.createElement("div");
      lockMsg.className = "dern-warn";
      lockMsg.textContent = "Dern vault is locked — unlock Dern or use your hardware/device passkey.";
      body.appendChild(lockMsg);
    } else if (opts.options.length === 0) {
      const empty = this.doc.createElement("div");
      empty.className = "dern-empty";
      empty.textContent = `No matching Dern passkey for ${opts.rpId}.`;
      body.appendChild(empty);
    } else {
      for (const pk of opts.options) {
        const btn = this.doc.createElement("button");
        btn.type = "button";
        btn.className = "dern-item-btn";
        btn.setAttribute("data-passkey-id", pk.credentialIdB64);

        const left = this.doc.createElement("div");
        const nm = this.doc.createElement("div");
        nm.className = "dern-item-title";
        nm.textContent = pk.userName;
        const sub = this.doc.createElement("div");
        sub.className = "dern-item-sub";
        sub.textContent = `${pk.name} • UV=1`;
        left.append(nm, sub);

        const badge = this.doc.createElement("span");
        badge.className = "dern-badge";
        badge.textContent = "Passkey";
        btn.append(left, badge);

        btn.addEventListener("click", (e) => {
          if (!this.isUserActivation(host, e)) return;
          this.hidePasskeySheet();
          opts.onSelectPasskey(pk);
        });
        body.appendChild(btn);
      }
    }
    card.appendChild(body);

    const actions = this.doc.createElement("div");
    actions.className = "dern-actions";
    const hwBtn = this.doc.createElement("button");
    hwBtn.type = "button";
    hwBtn.className = "dern-btn";
    hwBtn.setAttribute("data-action", "hardware-passkey-fallback");
    hwBtn.textContent = "Use hardware / device passkey";
    hwBtn.addEventListener("click", (e) => {
      if (!isValidUserGesture(e, this.requireTrusted)) return;
      this.hidePasskeySheet();
      opts.onHardwareFallback();
    });
    actions.appendChild(hwBtn);
    card.appendChild(actions);
    shadow.appendChild(card);
    this.guardPresentation(host, card);
  }

  /**
   * Shows Dern's fill confirmation page (an extension page, so its clicks come
   * from an extension process the web page cannot drive) in a locked host.
   */
  showFillConfirmation(opts: { token: string; url: string }): void {
    this.hideFillConfirmation();
    const { host, shadow } = this.createClosedHost("data-dern-fill-confirmation");
    this.confirmationHost = host;
    this.confirmationShadow = shadow;
    this.confirmationToken = opts.token;

    const card = this.doc.createElement("div");
    card.className = "dern-card dern-banner";
    const frame = this.doc.createElement("iframe");
    frame.className = "dern-confirmation-frame";
    frame.setAttribute("title", "Dern fill confirmation");
    frame.setAttribute("src", opts.url);
    card.appendChild(frame);
    shadow.appendChild(card);
    this.guardPresentation(host, frame);
  }

  /** Hides the fill confirmation, or only the one for `token` when given. */
  hideFillConfirmation(token?: string): void {
    if (token !== undefined && token !== this.confirmationToken) return;
    this.removeHost(this.confirmationHost);
    this.confirmationHost = null;
    this.confirmationShadow = null;
    this.confirmationToken = null;
  }

  /**
   * True when the confirmation for `token` has been visibly presented,
   * unobstructed, for long enough to accept the click its page reported.
   */
  isFillConfirmationPresented(token: string): boolean {
    const host = this.confirmationHost;
    if (!host || token !== this.confirmationToken) return false;
    if (!this.requirePresentedUi) return true;
    return this.guards.get(host)?.isContinuouslyPresented() ?? false;
  }

  hidePasskeySheet(): void {
    this.removeHost(this.passkeyHost);
    this.passkeyHost = null;
    this.passkeyShadow = null;
  }

  showToast(message: string, durationMs = 3500): void {
    this.hideToast();
    const { host, shadow } = this.createClosedHost("data-dern-toast");
    this.toastHost = host;
    this.toastShadow = shadow;

    const div = this.doc.createElement("div");
    div.className = "dern-toast";
    div.textContent = message;
    shadow.appendChild(div);
    this.toastTimer = setTimeout(() => this.hideToast(), durationMs);
  }

  hideToast(): void {
    if (this.toastTimer) {
      clearTimeout(this.toastTimer);
      this.toastTimer = null;
    }
    this.removeHost(this.toastHost);
    this.toastHost = null;
    this.toastShadow = null;
  }

  destroyAll(): void {
    this.hideFieldIcon();
    this.hideDropdown();
    this.hideSaveBanner();
    this.hidePasskeySheet();
    this.hideFillConfirmation();
    this.hideToast();
  }

  /**
   * Internal helper exposed strictly via reference (never attached to DOM!) for
   * automated unit tests verifying closed Shadow DOM isolation and UI clicks.
   */
  _getInternalShadowsForTest(): {
    icon: ShadowRoot | null;
    dropdown: ShadowRoot | null;
    banner: ShadowRoot | null;
    passkey: ShadowRoot | null;
    confirmation: ShadowRoot | null;
  } {
    return {
      icon: this.iconShadow,
      dropdown: this.dropdownShadow,
      banner: this.bannerShadow,
      passkey: this.passkeyShadow,
      confirmation: this.confirmationShadow
    };
  }
}
