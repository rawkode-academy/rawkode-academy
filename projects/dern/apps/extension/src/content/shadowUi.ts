import type {
  ExtensionMatchSummary,
  PasskeyOptionSummary,
  PendingSavePreview
} from "../shared/protocol.js";

export interface UserGestureCheckOptions {
  requireTrustedEvent?: boolean;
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
  max-height: 280px;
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
`;

export interface DropdownCallbacks {
  onSelectItem: (item: ExtensionMatchSummary) => void;
  onUseGeneratedPassword?: (password: string) => void;
  generatePassword: () => string;
}

export class ClosedShadowUi {
  private readonly doc: Document;
  private readonly win: Window;
  private readonly requireTrusted: boolean;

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
  private toastTimer: ReturnType<typeof setTimeout> | null = null;

  constructor(doc: Document, win: Window, opts?: UserGestureCheckOptions) {
    this.doc = doc;
    this.win = win;
    this.requireTrusted = opts?.requireTrustedEvent ?? true;
  }

  private createClosedHost(attrName: string): { host: HTMLElement; shadow: ShadowRoot } {
    const host = this.doc.createElement("dern-ui-portal");
    host.setAttribute(attrName, "1");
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
      if (!isValidUserGesture(e, this.requireTrusted)) return;
      onIconActivate(anchor);
    });
    shadow.appendChild(btn);
  }

  hideFieldIcon(): void {
    this.iconHost?.remove();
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
    const vw = this.win.innerWidth || 1024;
    const vh = this.win.innerHeight || 768;
    const left = Math.min(Math.max(8, Math.round(rect.left)), Math.max(8, vw - 328));
    const top = Math.min(Math.max(8, Math.round(rect.bottom + 6)), Math.max(8, vh - 260));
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
          if (!isValidUserGesture(e, this.requireTrusted)) return;
          this.hideDropdown();
          opts.callbacks.onSelectItem(item);
        });
        body.appendChild(btn);
      }
    }

    if (opts.showGenerator && !opts.locked && !opts.pairingRequired && opts.callbacks.onUseGeneratedPassword) {
      let generated = opts.callbacks.generatePassword();
      const genWrap = this.doc.createElement("div");
      genWrap.style.marginTop = "6px";
      const genPreview = this.doc.createElement("div");
      genPreview.className = "dern-gen-box";
      genPreview.textContent = generated;

      const btnRow = this.doc.createElement("div");
      btnRow.style.display = "flex";
      btnRow.style.gap = "6px";
      btnRow.style.marginTop = "6px";

      const useBtn = this.doc.createElement("button");
      useBtn.type = "button";
      useBtn.className = "dern-btn dern-btn-primary";
      useBtn.textContent = "Use Generated Password";
      useBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        if (!isValidUserGesture(e, this.requireTrusted)) return;
        this.hideDropdown();
        opts.callbacks.onUseGeneratedPassword?.(generated);
      });

      const regenBtn = this.doc.createElement("button");
      regenBtn.type = "button";
      regenBtn.className = "dern-btn";
      regenBtn.textContent = "Regenerate";
      regenBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        if (!isValidUserGesture(e, this.requireTrusted)) return;
        generated = opts.callbacks.generatePassword();
        genPreview.textContent = generated;
      });

      btnRow.append(useBtn, regenBtn);
      genWrap.append(genPreview, btnRow);
      body.appendChild(genWrap);
    }

    card.appendChild(body);
    shadow.appendChild(card);
  }

  hideDropdown(): void {
    this.dropdownHost?.remove();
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
        if (!isValidUserGesture(e, this.requireTrusted)) return;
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
        if (!isValidUserGesture(e, this.requireTrusted)) return;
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
        if (!isValidUserGesture(e, this.requireTrusted)) return;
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
  }

  hideSaveBanner(): void {
    this.bannerHost?.remove();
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
        if (!isValidUserGesture(e, this.requireTrusted)) return;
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
    card.className = "dern-card dern-banner";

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
          if (!isValidUserGesture(e, this.requireTrusted)) return;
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
  }

  hidePasskeySheet(): void {
    this.passkeyHost?.remove();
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
    this.toastHost?.remove();
    this.toastHost = null;
    this.toastShadow = null;
  }

  destroyAll(): void {
    this.hideFieldIcon();
    this.hideDropdown();
    this.hideSaveBanner();
    this.hidePasskeySheet();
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
  } {
    return {
      icon: this.iconShadow,
      dropdown: this.dropdownShadow,
      banner: this.bannerShadow,
      passkey: this.passkeyShadow
    };
  }
}
