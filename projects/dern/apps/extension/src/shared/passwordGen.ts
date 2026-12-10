import { EFF_WORDLIST } from "./wordlist.js";

/**
 * Unified CSPRNG secret generator & strength meter matching
 * `crates/dern-core/src/generate.rs` and `crates/dern-watchtower/src/audit.rs`.
 *
 * SECURITY INVARIANT: All randomness uses `crypto.getRandomValues` with
 * unbiased 32-bit rejection sampling (zero insecure PRNGs anywhere).
 */

export const PASSWORD_MIN_LEN = 8;
export const PASSWORD_MAX_LEN = 128;
export const PASSPHRASE_MIN_WORDS = 3;
export const PASSPHRASE_MAX_WORDS = 12;
export const PIN_MIN_LEN = 4;
export const PIN_MAX_LEN = 16;
export const API_TOKEN_MIN_BYTES = 16;
export const API_TOKEN_MAX_BYTES = 64;

export const LOWERCASE = "abcdefghijklmnopqrstuvwxyz";
export const UPPERCASE = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
export const DIGITS = "0123456789";
export const SYMBOLS = "!#$%&()*+,-./:;<=>?@[]^_{|}~";
export const AMBIGUOUS_CHARS = "0O1lI";
export const PASSPHRASE_SYMBOLS = "!@#$%&*+=?";

const AMBIGUOUS = new Set([...AMBIGUOUS_CHARS]);

export type StrengthLevel = "weak" | "fair" | "good" | "strong";

export type PasswordIssue =
  | "shortLength"
  | "commonDictionaryWord"
  | "keyboardWalk"
  | "repeatedPattern"
  | "sequentialPattern"
  | "lowDiversity"
  | "lowEntropy";

export interface GeneratorStrength {
  theoreticalBits: number;
  shannonBits: number;
  effectiveBits: number;
  level: StrengthLevel;
  poolSize: number;
  score: number;
  issues: PasswordIssue[];
}

export interface PasswordAudit {
  length: number;
  shannonBits: number;
  effectiveBits: number;
  level: StrengthLevel;
  score: number;
  issues: PasswordIssue[];
}

export interface PasswordGeneratorOptions {
  length: number;
  uppercase: boolean;
  lowercase: boolean;
  digits: boolean;
  symbols: boolean;
  customCharset?: string | null;
  excludeAmbiguous?: boolean;
  avoidAmbiguous?: boolean;
}

export const DEFAULT_PASSWORD_OPTIONS: PasswordGeneratorOptions = {
  length: 20,
  uppercase: true,
  lowercase: true,
  digits: true,
  symbols: true,
  customCharset: null,
  excludeAmbiguous: true,
  avoidAmbiguous: true
};

export type WordCase = "lower" | "title" | "upper" | "randomWord";

export interface PassphraseOptions {
  words: number;
  separator: string;
  case: WordCase;
  includeNumber: boolean;
  includeSymbol: boolean;
}

export const DEFAULT_PASSPHRASE_OPTIONS: PassphraseOptions = {
  words: 6,
  separator: "-",
  case: "lower",
  includeNumber: false,
  includeSymbol: false
};

export interface PinOptions {
  length: number;
  avoidTrivial: boolean;
}

export const DEFAULT_PIN_OPTIONS: PinOptions = {
  length: 6,
  avoidTrivial: true
};

export type ApiTokenFormat = "hex" | "base64Url" | "uuidV4";

export interface ApiTokenOptions {
  format: ApiTokenFormat;
  byteLen: number;
  prefix?: string | null;
}

export const DEFAULT_API_TOKEN_OPTIONS: ApiTokenOptions = {
  format: "base64Url",
  byteLen: 32,
  prefix: null
};

export type GeneratorPreset = "password" | "passphrase" | "pin" | "apiToken";

export type GeneratorRequest =
  | { kind: "password"; options?: Partial<PasswordGeneratorOptions> }
  | { kind: "passphrase"; options?: Partial<PassphraseOptions> }
  | { kind: "pin"; options?: Partial<PinOptions> }
  | { kind: "apiToken"; options?: Partial<ApiTokenOptions> };

export interface GeneratedSecret {
  kind: GeneratorPreset;
  value: string;
  strength: GeneratorStrength;
}

const utf8Encoder = new TextEncoder();

function isControlCodePoint(cp: number): boolean {
  return (cp >= 0x00 && cp <= 0x1f) || (cp >= 0x7f && cp <= 0x9f);
}

function hasControlChars(s: string): boolean {
  for (const ch of s) {
    const cp = ch.codePointAt(0) ?? 0;
    if (isControlCodePoint(cp)) return true;
  }
  return false;
}

function randomUint32(): number {
  const buf = new Uint32Array(1);
  globalThis.crypto.getRandomValues(buf);
  return buf[0] ?? 0;
}

export function randomBytes(byteLength: number): Uint8Array {
  if (!Number.isInteger(byteLength) || byteLength < 0) {
    throw new RangeError(`invalid byteLength: ${byteLength}`);
  }
  const out = new Uint8Array(byteLength);
  if (byteLength > 0) {
    globalThis.crypto.getRandomValues(out);
  }
  return out;
}

/**
 * Unbiased uniform index in `0..maxExclusive` via 32-bit `crypto.getRandomValues`
 * rejection sampling (zero modulo bias).
 */
export function randomIndex(maxExclusive: number): number {
  if (!Number.isInteger(maxExclusive) || maxExclusive <= 0 || maxExclusive > 0x1_0000_0000) {
    throw new RangeError(`invalid maxExclusive: ${maxExclusive}`);
  }
  if (maxExclusive === 1) return 0;
  const limit = Math.floor(0x1_0000_0000 / maxExclusive) * maxExclusive;
  while (true) {
    const val = randomUint32();
    if (val < limit) {
      return val % maxExclusive;
    }
  }
}

function filterChars(raw: string, excludeAmbiguous: boolean): string[] {
  const out: string[] = [];
  const seen = new Set<string>();
  for (const ch of raw) {
    const cp = ch.codePointAt(0) ?? 0;
    if (isControlCodePoint(cp)) {
      throw new Error("control characters are not allowed in password charset");
    }
    if (excludeAmbiguous && AMBIGUOUS.has(ch)) {
      continue;
    }
    if (!seen.has(ch)) {
      seen.add(ch);
      out.push(ch);
    }
  }
  return out;
}

function resolveExcludeAmbiguous(opts: Partial<PasswordGeneratorOptions>): boolean {
  if (typeof opts.excludeAmbiguous === "boolean") return opts.excludeAmbiguous;
  if (typeof opts.avoidAmbiguous === "boolean") return opts.avoidAmbiguous;
  return DEFAULT_PASSWORD_OPTIONS.excludeAmbiguous ?? true;
}

function buildPasswordPools(opts: Partial<PasswordGeneratorOptions> = {}): {
  length: number;
  classes: string[][];
  pool: string[];
} {
  const length = opts.length ?? DEFAULT_PASSWORD_OPTIONS.length;
  if (!Number.isInteger(length) || length < PASSWORD_MIN_LEN || length > PASSWORD_MAX_LEN) {
    throw new RangeError(
      `password length must be ${PASSWORD_MIN_LEN}..=${PASSWORD_MAX_LEN}, got ${length}`
    );
  }

  const uppercase = opts.uppercase ?? DEFAULT_PASSWORD_OPTIONS.uppercase;
  const lowercase = opts.lowercase ?? DEFAULT_PASSWORD_OPTIONS.lowercase;
  const digits = opts.digits ?? DEFAULT_PASSWORD_OPTIONS.digits;
  const symbols = opts.symbols ?? DEFAULT_PASSWORD_OPTIONS.symbols;
  const excludeAmbiguous = resolveExcludeAmbiguous(opts);

  const classes: string[][] = [];
  if (uppercase) classes.push(filterChars(UPPERCASE, excludeAmbiguous));
  if (lowercase) classes.push(filterChars(LOWERCASE, excludeAmbiguous));
  if (digits) classes.push(filterChars(DIGITS, excludeAmbiguous));
  if (symbols) classes.push(filterChars(SYMBOLS, excludeAmbiguous));

  if (opts.customCharset && opts.customCharset.length > 0) {
    const filtered = filterChars(opts.customCharset, excludeAmbiguous);
    if (filtered.length === 0) {
      throw new Error("custom charset contains only excluded ambiguous characters");
    }
    classes.push(filtered);
  }

  const nonEmptyClasses = classes.filter((c) => c.length > 0);
  if (nonEmptyClasses.length === 0) {
    throw new Error("at least one password character class must be enabled");
  }

  const poolSet = new Set<string>();
  const pool: string[] = [];
  for (const cls of nonEmptyClasses) {
    for (const ch of cls) {
      if (!poolSet.has(ch)) {
        poolSet.add(ch);
        pool.push(ch);
      }
    }
  }

  return { length, classes: nonEmptyClasses, pool };
}

export function generatePassword(opts: Partial<PasswordGeneratorOptions> = {}): string {
  const { length, classes, pool } = buildPasswordPools(opts);
  const chars: string[] = [];

  for (const cls of classes) {
    if (chars.length < length) {
      chars.push(cls[randomIndex(cls.length)]!);
    }
  }
  while (chars.length < length) {
    chars.push(pool[randomIndex(pool.length)]!);
  }

  for (let i = chars.length - 1; i > 0; i -= 1) {
    const j = randomIndex(i + 1);
    const tmp = chars[i]!;
    chars[i] = chars[j]!;
    chars[j] = tmp;
  }

  return chars.join("");
}

function availablePassphraseSymbols(separator: string): string[] {
  const sepSet = new Set([...separator]);
  const filtered = [...PASSPHRASE_SYMBOLS].filter((ch) => !sepSet.has(ch));
  return filtered.length > 0 ? filtered : [...PASSPHRASE_SYMBOLS];
}

function validatePassphraseOptions(opts: PassphraseOptions): void {
  if (
    !Number.isInteger(opts.words) ||
    opts.words < PASSPHRASE_MIN_WORDS ||
    opts.words > PASSPHRASE_MAX_WORDS
  ) {
    throw new RangeError(
      `passphrase word count must be ${PASSPHRASE_MIN_WORDS}..=${PASSPHRASE_MAX_WORDS}, got ${opts.words}`
    );
  }
  const sepCodepoints = [...opts.separator];
  if (sepCodepoints.length > 8 || hasControlChars(opts.separator)) {
    throw new Error("passphrase separator must be at most 8 non-control characters");
  }
}

function titleCaseAscii(word: string): string {
  if (!word) return word;
  return word.charAt(0).toUpperCase() + word.slice(1);
}

function normalizePassphraseArgs(
  wordCountOrOpts?: number | Partial<PassphraseOptions>,
  separatorArg?: string
): PassphraseOptions {
  if (typeof wordCountOrOpts === "number") {
    return {
      ...DEFAULT_PASSPHRASE_OPTIONS,
      words: wordCountOrOpts,
      separator: separatorArg ?? DEFAULT_PASSPHRASE_OPTIONS.separator
    };
  }
  if (wordCountOrOpts && typeof wordCountOrOpts === "object") {
    return { ...DEFAULT_PASSPHRASE_OPTIONS, ...wordCountOrOpts };
  }
  return { ...DEFAULT_PASSPHRASE_OPTIONS, words: 5, separator: separatorArg ?? "-" };
}

export function generatePassphrase(
  wordCountOrOpts?: number | Partial<PassphraseOptions>,
  separator?: string
): string {
  const opts = normalizePassphraseArgs(wordCountOrOpts, separator);
  validatePassphraseOptions(opts);

  const chosen: string[] = [];
  const capMask: boolean[] = [];

  for (let i = 0; i < opts.words; i += 1) {
    const word = EFF_WORDLIST[randomIndex(EFF_WORDLIST.length)]!;
    switch (opts.case) {
      case "lower":
        chosen.push(word);
        capMask.push(false);
        break;
      case "title":
        chosen.push(titleCaseAscii(word));
        capMask.push(true);
        break;
      case "upper":
        chosen.push(word.toUpperCase());
        capMask.push(true);
        break;
      case "randomWord": {
        const cap = randomIndex(2) === 1;
        capMask.push(cap);
        chosen.push(cap ? titleCaseAscii(word) : word);
        break;
      }
    }
  }

  if (opts.case === "randomWord" && opts.words >= 2) {
    const anyCap = capMask.some(Boolean);
    const anyLow = capMask.some((c) => !c);
    if (!anyCap) {
      const flip = randomIndex(opts.words);
      chosen[flip] = titleCaseAscii(chosen[flip]!);
    } else if (!anyLow) {
      const flip = randomIndex(opts.words);
      chosen[flip] = chosen[flip]!.toLowerCase();
    }
  }

  if (opts.includeNumber) {
    const target = randomIndex(opts.words);
    const digit = String(randomIndex(10));
    chosen[target] = `${chosen[target]!}${digit}`;
  }

  if (opts.includeSymbol) {
    const syms = availablePassphraseSymbols(opts.separator);
    const target = randomIndex(opts.words);
    const sym = syms[randomIndex(syms.length)]!;
    chosen[target] = `${chosen[target]!}${sym}`;
  }

  return chosen.join(opts.separator);
}

export function isTrivialPin(pinOrDigits: string | number[]): boolean {
  const digits =
    typeof pinOrDigits === "string"
      ? [...pinOrDigits].map((ch) => Number.parseInt(ch, 10))
      : pinOrDigits;
  if (digits.length === 0 || digits.some((d) => !Number.isInteger(d) || d < 0 || d > 9)) {
    return false;
  }
  if (digits.every((d) => d === digits[0])) {
    return true;
  }
  if (digits.length < 2) return true;
  let asc = true;
  let desc = true;
  for (let i = 0; i < digits.length - 1; i += 1) {
    const a = digits[i]!;
    const b = digits[i + 1]!;
    if ((a + 1) % 10 !== b && a + 1 !== b) asc = false;
    if ((b + 1) % 10 !== a && b + 1 !== a) desc = false;
  }
  return asc || desc;
}

export function generatePin(opts: Partial<PinOptions> = {}): string {
  const merged: PinOptions = { ...DEFAULT_PIN_OPTIONS, ...opts };
  if (!Number.isInteger(merged.length) || merged.length < PIN_MIN_LEN || merged.length > PIN_MAX_LEN) {
    throw new RangeError(`PIN length must be ${PIN_MIN_LEN}..=${PIN_MAX_LEN}, got ${merged.length}`);
  }

  const digits = new Array<number>(merged.length);
  while (true) {
    for (let i = 0; i < merged.length; i += 1) {
      digits[i] = randomIndex(10);
    }
    if (!merged.avoidTrivial || !isTrivialPin(digits)) {
      break;
    }
  }
  return digits.join("");
}

function encodeBase64UrlNoPad(bytes: Uint8Array): string {
  let bin = "";
  for (let i = 0; i < bytes.length; i += 1) {
    bin += String.fromCharCode(bytes[i]!);
  }
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function encodeHexLower(bytes: Uint8Array): string {
  let out = "";
  for (let i = 0; i < bytes.length; i += 1) {
    out += bytes[i]!.toString(16).padStart(2, "0");
  }
  return out;
}

export function generateApiToken(opts: Partial<ApiTokenOptions> = {}): string {
  const merged: ApiTokenOptions = { ...DEFAULT_API_TOKEN_OPTIONS, ...opts };
  const prefix = merged.prefix ?? null;
  if (prefix !== null && prefix.length > 0) {
    const prefixBytes = utf8Encoder.encode(prefix);
    if (prefixBytes.length > 32 || hasControlChars(prefix) || /\s/.test(prefix)) {
      throw new Error(
        "API token prefix must be at most 32 non-whitespace non-control characters"
      );
    }
  }

  let core: string;
  if (merged.format === "uuidV4") {
    const bytes = randomBytes(16);
    bytes[6] = ((bytes[6] ?? 0) & 0x0f) | 0x40;
    bytes[8] = ((bytes[8] ?? 0) & 0x3f) | 0x80;
    const raw = encodeHexLower(bytes);
    core = `${raw.slice(0, 8)}-${raw.slice(8, 12)}-${raw.slice(12, 16)}-${raw.slice(16, 20)}-${raw.slice(20, 32)}`;
  } else {
    if (
      !Number.isInteger(merged.byteLen) ||
      merged.byteLen < API_TOKEN_MIN_BYTES ||
      merged.byteLen > API_TOKEN_MAX_BYTES
    ) {
      throw new RangeError(
        `API token byte length must be ${API_TOKEN_MIN_BYTES}..=${API_TOKEN_MAX_BYTES}, got ${merged.byteLen}`
      );
    }
    const bytes = randomBytes(merged.byteLen);
    core = merged.format === "hex" ? encodeHexLower(bytes) : encodeBase64UrlNoPad(bytes);
  }

  return prefix && prefix.length > 0 ? `${prefix}${core}` : core;
}

export function strengthLevelFromBits(effectiveBits: number): StrengthLevel {
  if (effectiveBits < 40) return "weak";
  if (effectiveBits < 60) return "fair";
  if (effectiveBits < 80) return "good";
  return "strong";
}

export function shannonEntropyBits(secret: string): number {
  const counts = new Map<string, number>();
  let total = 0;
  for (const ch of secret) {
    counts.set(ch, (counts.get(ch) ?? 0) + 1);
    total += 1;
  }
  if (total === 0) return 0;
  let hPerChar = 0;
  for (const cnt of counts.values()) {
    const p = cnt / total;
    hPerChar += -p * Math.log2(p);
  }
  return Math.max(0, hPerChar * total);
}

const GENERATE_WALKS: readonly string[] = [
  "qwertyuiop",
  "asdfghjkl",
  "zxcvbnm",
  "1234567890",
  "0987654321",
  "qazwsxedcrfvtgbyhnujmikolp"
];

function hasKeyboardWalkOrSeq(chars: string[]): number {
  const cps = chars.map((c) => c.codePointAt(0) ?? 0);
  let penaltyChars = 0;
  for (let i = 0; i + 3 <= cps.length; i += 1) {
    const a = cps[i]!;
    const b = cps[i + 1]!;
    const c = cps[i + 2]!;
    if ((a === b && b === c) || (b - a === 1 && c - b === 1) || (a - b === 1 && b - c === 1)) {
      penaltyChars += 1;
    }
  }

  const asciiLowerBytes: number[] = [];
  for (const ch of chars) {
    const cp = ch.codePointAt(0) ?? 0;
    if (cp <= 0x7f) {
      asciiLowerBytes.push(ch.toLowerCase().charCodeAt(0));
    }
  }

  for (const walk of GENERATE_WALKS) {
    const walkRev = [...walk].reverse().join("");
    const maxLen = Math.min(walk.length, asciiLowerBytes.length);
    const asciiStr = String.fromCharCode(...asciiLowerBytes);
    for (let len = 4; len <= maxLen; len += 1) {
      for (let i = 0; i <= asciiStr.length - len; i += 1) {
        const slice = asciiStr.slice(i, i + len);
        if (walk.includes(slice) || walkRev.includes(slice)) {
          penaltyChars = Math.max(penaltyChars, Math.max(0, len - 2));
        }
      }
    }
  }
  return penaltyChars;
}

const COMMON_DICTIONARY_WORDS: readonly string[] = [
  "password", "passw0rd", "admin", "administrator", "welcome", "letmein", "qwerty",
  "dragon", "monkey", "sunshine", "princess", "football", "baseball", "basketball",
  "iloveyou", "trustno1", "shadow", "master", "superman", "batman", "pokemon",
  "charlie", "michael", "jessica", "jennifer", "ashley", "matthew", "daniel",
  "andrew", "joshua", "thomas", "cookie", "pepper", "ginger", "summer", "winter",
  "spring", "autumn", "secret", "hunter", "freedom", "whatever", "buster",
  "soccer", "hockey", "cheese", "coffee", "orange", "purple", "silver", "golden",
  "flower", "matrix", "london", "paris", "america", "access", "change", "default",
  "rootuser", "login", "signin", "oracle", "google", "amazon", "apple", "github",
  "test", "guest", "sample", "demo", "foobar"
];

const AUDIT_KEYBOARD_ROWS: readonly string[] = [
  "qwertyuiop",
  "asdfghjkl",
  "zxcvbnm",
  "1234567890",
  "qazwsxedcrfvtgbyhnujmikolp",
  "1qaz2wsx3edc4rfv5tgb"
];

function normalizeLeet(s: string): string {
  let out = "";
  for (const ch of s) {
    const lower = ch.toLowerCase();
    switch (lower) {
      case "@":
      case "4":
        out += "a";
        break;
      case "8":
        out += "b";
        break;
      case "3":
        out += "e";
        break;
      case "6":
        out += "g";
        break;
      case "1":
      case "!":
      case "|":
        out += "i";
        break;
      case "0":
        out += "o";
        break;
      case "$":
      case "5":
        out += "s";
        break;
      case "7":
      case "+":
        out += "t";
        break;
      case "2":
        out += "z";
        break;
      default:
        out += lower;
    }
  }
  return out;
}

function containsDictionaryWord(password: string): boolean {
  const lower = password.toLowerCase();
  const leet = normalizeLeet(password);
  for (const word of COMMON_DICTIONARY_WORDS) {
    if (word.length >= 4 && (lower.includes(word) || leet.includes(word))) {
      return true;
    }
  }
  return false;
}

function bytesContainWindow4(haystack: Uint8Array, needle: Uint8Array): boolean {
  for (let i = 0; i <= haystack.length - 4; i += 1) {
    if (
      haystack[i] === needle[0] &&
      haystack[i + 1] === needle[1] &&
      haystack[i + 2] === needle[2] &&
      haystack[i + 3] === needle[3]
    ) {
      return true;
    }
  }
  return false;
}

function containsKeyboardWalk(password: string): boolean {
  const lowerBytes = utf8Encoder.encode(password.toLowerCase());
  if (lowerBytes.length < 4) return false;
  for (const row of AUDIT_KEYBOARD_ROWS) {
    const rowBytes = utf8Encoder.encode(row);
    const revBytes = new Uint8Array(rowBytes).reverse();
    for (let i = 0; i <= lowerBytes.length - 4; i += 1) {
      const chunk = lowerBytes.subarray(i, i + 4);
      if (bytesContainWindow4(rowBytes, chunk) || bytesContainWindow4(revBytes, chunk)) {
        return true;
      }
    }
  }
  return false;
}

function containsRepeatPattern(chars: string[]): boolean {
  if (chars.length < 3) return false;
  for (let i = 0; i <= chars.length - 3; i += 1) {
    if (chars[i] === chars[i + 1] && chars[i + 1] === chars[i + 2]) {
      return true;
    }
  }
  const maxBlock = Math.floor(chars.length / 2);
  for (let block = 2; block <= maxBlock; block += 1) {
    for (let i = 0; i <= chars.length - block * 2; i += 1) {
      let equal = true;
      for (let j = 0; j < block; j += 1) {
        if (chars[i + j] !== chars[i + block + j]) {
          equal = false;
          break;
        }
      }
      if (equal) return true;
    }
  }
  return false;
}

function containsSequenceRun(chars: string[]): boolean {
  if (chars.length < 4) return false;
  const cps = chars.map((c) => c.codePointAt(0) ?? 0);
  for (let i = 0; i <= cps.length - 4; i += 1) {
    const a = cps[i]!;
    const b = cps[i + 1]!;
    const c = cps[i + 2]!;
    const d = cps[i + 3]!;
    if ((b - a === 1 && c - b === 1 && d - c === 1) || (a - b === 1 && b - c === 1 && c - d === 1)) {
      return true;
    }
  }
  return false;
}

function classCount(chars: string[]): number {
  let lower = false;
  let upper = false;
  let digit = false;
  let sym = false;
  for (const ch of chars) {
    const cp = ch.codePointAt(0) ?? 0;
    if (cp >= 97 && cp <= 122) lower = true;
    else if (cp >= 65 && cp <= 90) upper = true;
    else if (cp >= 48 && cp <= 57) digit = true;
    else sym = true;
  }
  return Number(lower) + Number(upper) + Number(digit) + Number(sym);
}

/**
 * Computes raw `dern_core::generate::measure_strength` metrics before
 * Watchtower dictionary/pattern audit penalties.
 */
export function measureCoreStrength(secret: string): {
  theoreticalBits: number;
  shannonBits: number;
  effectiveBits: number;
  level: StrengthLevel;
  poolSize: number;
} {
  const chars = [...secret];
  if (chars.length === 0) {
    return {
      theoreticalBits: 0,
      shannonBits: 0,
      effectiveBits: 0,
      level: "weak",
      poolSize: 0
    };
  }

  let hasLower = false;
  let hasUpper = false;
  let hasDigit = false;
  let hasSymbol = false;
  let hasNonAscii = false;
  for (const ch of chars) {
    const cp = ch.codePointAt(0) ?? 0;
    if (cp >= 97 && cp <= 122) hasLower = true;
    else if (cp >= 65 && cp <= 90) hasUpper = true;
    else if (cp >= 48 && cp <= 57) hasDigit = true;
    else if (cp <= 0x7f) hasSymbol = true;
    else hasNonAscii = true;
  }

  let poolSize = 0;
  if (hasLower) poolSize += 26;
  if (hasUpper) poolSize += 26;
  if (hasDigit) poolSize += 10;
  if (hasSymbol) poolSize += 32;
  if (hasNonAscii) poolSize += 64;

  const theoreticalBits = poolSize > 1 ? chars.length * Math.log2(poolSize) : 0;
  const shannonBits = shannonEntropyBits(secret);

  const penaltyChars = hasKeyboardWalkOrSeq(chars);
  const effectiveLen = Math.max(1, chars.length - penaltyChars);
  const perCharBits = poolSize > 1 ? Math.log2(poolSize) : 0;
  const patternCapped = effectiveLen * perCharBits;
  const uniq = new Set(chars).size;
  const diversityRatio = uniq / chars.length;

  let effectiveBits: number;
  if (penaltyChars >= Math.max(0, chars.length - 2) && chars.length >= 4) {
    effectiveBits = Math.min(shannonBits, patternCapped, 24.0);
  } else {
    const base = Math.min(patternCapped, theoreticalBits);
    effectiveBits = Math.max(
      base * (0.4 + 0.6 * Math.sqrt(diversityRatio)),
      Math.min(shannonBits, base)
    );
  }

  return {
    theoreticalBits,
    shannonBits,
    effectiveBits,
    level: strengthLevelFromBits(effectiveBits),
    poolSize
  };
}

/**
 * Evaluates live secret strength combining `dern_core::generate::measure_strength`
 * with local Watchtower weak-pattern penalties (`dern_watchtower::audit::audit_password`).
 */
export function measureStrength(secret: string): GeneratorStrength {
  const chars = [...secret];
  const base = measureCoreStrength(secret);
  if (chars.length === 0) {
    return {
      ...base,
      score: 0,
      issues: ["shortLength", "lowDiversity", "lowEntropy"]
    };
  }

  let effectiveBits = base.effectiveBits;
  const issues: PasswordIssue[] = [];

  if (chars.length < 12) {
    issues.push("shortLength");
    if (chars.length < 8) {
      effectiveBits = Math.min(effectiveBits, 28.0);
    }
  }
  if (containsDictionaryWord(secret)) {
    issues.push("commonDictionaryWord");
    effectiveBits = Math.min(effectiveBits * 0.45, 38.0);
  }
  if (containsKeyboardWalk(secret)) {
    issues.push("keyboardWalk");
    effectiveBits = Math.min(effectiveBits * 0.55, 45.0);
  }
  if (containsRepeatPattern(chars)) {
    issues.push("repeatedPattern");
    effectiveBits = Math.min(effectiveBits * 0.65, 52.0);
  }
  if (containsSequenceRun(chars)) {
    issues.push("sequentialPattern");
    effectiveBits = Math.min(effectiveBits * 0.65, 52.0);
  }
  if (classCount(chars) < 3 && chars.length < 16) {
    issues.push("lowDiversity");
    effectiveBits = Math.min(effectiveBits * 0.8, 58.0);
  }

  const level = strengthLevelFromBits(effectiveBits);
  if (level === "weak" || level === "fair") {
    issues.push("lowEntropy");
  }
  const score = Math.round(Math.min(100, Math.max(0, effectiveBits)));

  return {
    theoreticalBits: base.theoreticalBits,
    shannonBits: base.shannonBits,
    effectiveBits,
    level,
    poolSize: base.poolSize,
    score,
    issues
  };
}

/**
 * Watchtower-compatible password audit summary (`dern_watchtower::audit::audit_password`).
 */
export function auditPassword(password: string): PasswordAudit {
  const chars = [...password];
  const strength = measureStrength(password);
  return {
    length: chars.length,
    shannonBits: strength.shannonBits,
    effectiveBits: strength.effectiveBits,
    level: strength.level,
    score: strength.score,
    issues: strength.issues
  };
}

export function passwordConfigStrength(opts: Partial<PasswordGeneratorOptions> = {}): GeneratorStrength {
  const { length, pool } = buildPasswordPools(opts);
  const poolSize = pool.length;
  const bits = poolSize > 1 ? length * Math.log2(poolSize) : 0;
  return {
    theoreticalBits: bits,
    shannonBits: bits,
    effectiveBits: bits,
    level: strengthLevelFromBits(bits),
    poolSize,
    score: Math.round(Math.min(100, Math.max(0, bits))),
    issues: length < 12 ? ["shortLength"] : []
  };
}

export function passphraseConfigStrength(opts: Partial<PassphraseOptions> = {}): GeneratorStrength {
  const merged: PassphraseOptions = { ...DEFAULT_PASSPHRASE_OPTIONS, ...opts };
  validatePassphraseOptions(merged);
  const poolSize = EFF_WORDLIST.length;
  let bits = merged.words * Math.log2(poolSize);
  if (merged.case === "randomWord" && merged.words >= 2) {
    bits += merged.words - 1;
  }
  if (merged.includeNumber) {
    bits += Math.log2(10) + Math.log2(merged.words);
  }
  if (merged.includeSymbol) {
    const symCount = availablePassphraseSymbols(merged.separator).length;
    bits += Math.log2(symCount) + Math.log2(merged.words);
  }
  const level = strengthLevelFromBits(bits);
  return {
    theoreticalBits: bits,
    shannonBits: bits,
    effectiveBits: bits,
    level,
    poolSize,
    score: Math.round(Math.min(100, Math.max(0, bits))),
    issues: level === "weak" || level === "fair" ? ["lowEntropy"] : []
  };
}

export function estimatePasswordEntropyBits(opts: Partial<PasswordGeneratorOptions>): number {
  const merged: PasswordGeneratorOptions = { ...DEFAULT_PASSWORD_OPTIONS, ...opts };
  const excludeAmb = resolveExcludeAmbiguous(opts);
  let pool = 0;
  if (merged.uppercase) pool += excludeAmb ? 24 : 26;
  if (merged.lowercase) pool += excludeAmb ? 25 : 26;
  if (merged.digits) pool += excludeAmb ? 8 : 10;
  if (merged.symbols) pool += SYMBOLS.length;
  if (merged.customCharset) {
    pool += filterChars(merged.customCharset, excludeAmb).length;
  }
  if (pool <= 1) pool = 36;
  return Math.round(merged.length * Math.log2(pool));
}

export function generateSecret(req: GeneratorRequest): GeneratedSecret {
  switch (req.kind) {
    case "password": {
      const value = generatePassword(req.options);
      return {
        kind: "password",
        value,
        strength: measureStrength(value)
      };
    }
    case "passphrase": {
      const opts = { ...DEFAULT_PASSPHRASE_OPTIONS, ...req.options };
      const value = generatePassphrase(opts);
      const base = passphraseConfigStrength(opts);
      const shannonBits = shannonEntropyBits(value);
      return {
        kind: "passphrase",
        value,
        strength: {
          ...base,
          shannonBits
        }
      };
    }
    case "pin": {
      const opts = { ...DEFAULT_PIN_OPTIONS, ...req.options };
      const value = generatePin(opts);
      const bits = opts.length * Math.log2(10);
      const level = strengthLevelFromBits(bits);
      return {
        kind: "pin",
        value,
        strength: {
          theoreticalBits: bits,
          shannonBits: shannonEntropyBits(value),
          effectiveBits: bits,
          level,
          poolSize: 10,
          score: Math.round(Math.min(100, Math.max(0, bits))),
          issues: level === "weak" || level === "fair" ? ["lowEntropy"] : []
        }
      };
    }
    case "apiToken": {
      const opts = { ...DEFAULT_API_TOKEN_OPTIONS, ...req.options };
      const value = generateApiToken(opts);
      const bits = opts.format === "uuidV4" ? 122 : opts.byteLen * 8;
      const poolSize = opts.format === "base64Url" ? 64 : 16;
      const level = strengthLevelFromBits(bits);
      return {
        kind: "apiToken",
        value,
        strength: {
          theoreticalBits: bits,
          shannonBits: shannonEntropyBits(value),
          effectiveBits: bits,
          level,
          poolSize,
          score: Math.round(Math.min(100, Math.max(0, bits))),
          issues: []
        }
      };
    }
  }
}
