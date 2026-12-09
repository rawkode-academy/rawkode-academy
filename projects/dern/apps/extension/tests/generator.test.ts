import { describe, expect, it, vi } from "vitest";
import fs from "node:fs";
import path from "node:path";
import { EFF_WORDLIST } from "../src/shared/wordlist.js";
import {
  AMBIGUOUS_CHARS,
  DEFAULT_PASSWORD_OPTIONS,
  DIGITS,
  LOWERCASE,
  PASSPHRASE_SYMBOLS,
  SYMBOLS,
  UPPERCASE,
  auditPassword,
  estimatePasswordEntropyBits,
  generateApiToken,
  generatePassphrase,
  generatePassword,
  generatePin,
  generateSecret,
  isTrivialPin,
  measureStrength,
  passphraseConfigStrength,
  randomIndex
} from "../src/shared/passwordGen.js";

describe("Unified CSPRNG Secret Generator & EFF_WORDLIST", () => {
  it("contains all 4,096 unique sorted lowercase ASCII words matching dern-core EFF_WORDLIST", () => {
    expect(EFF_WORDLIST).toHaveLength(4096);
    const seen = new Set<string>();
    let prev = "";
    for (const w of EFF_WORDLIST) {
      expect(w.length).toBeGreaterThanOrEqual(4);
      expect(w.length).toBeLessThanOrEqual(8);
      expect(/^[a-z]+$/.test(w)).toBe(true);
      expect(w > prev).toBe(true);
      expect(seen.has(w)).toBe(false);
      seen.add(w);
      prev = w;
    }

    const generateRsPath = path.resolve(
      import.meta.dirname,
      "../../../crates/dern-core/src/generate.rs"
    );
    if (fs.existsSync(generateRsPath)) {
      const rustSrc = fs.readFileSync(generateRsPath, "utf8");
      const m = rustSrc.match(/pub const EFF_WORDLIST: &\[&str\] = &\[([\s\S]*?)\];/);
      expect(m).not.toBeNull();
      const rustWords = Array.from(m![1]!.matchAll(/"([a-z]+)"/g), (x) => x[1]!);
      expect(EFF_WORDLIST).toEqual(rustWords);
    }
  });

  it("performs unbiased 32-bit rejection sampling without modulo bias", () => {
    // For maxExclusive = 3, 2^32 % 3 = 1, so limit = 0xFFFFFFFF.
    // Value 0xFFFFFFFF MUST be rejected and redrawn!
    const spy = vi.spyOn(globalThis.crypto, "getRandomValues");
    let callCount = 0;
    spy.mockImplementation((arr) => {
      const view = arr as Uint32Array;
      callCount += 1;
      view[0] = callCount === 1 ? 0xffff_ffff : 5;
      return arr;
    });
    try {
      expect(randomIndex(3)).toBe(2);
      expect(callCount).toBe(2);
    } finally {
      spy.mockRestore();
    }

    expect(() => randomIndex(0)).toThrow(RangeError);
    expect(() => randomIndex(-4)).toThrow(RangeError);
    expect(() => randomIndex(2.5)).toThrow(RangeError);
  });

  it("generates passwords guaranteeing all enabled classes, exact symbol set, and ambiguous filtering", () => {
    for (let i = 0; i < 32; i += 1) {
      const pw = generatePassword({
        ...DEFAULT_PASSWORD_OPTIONS,
        length: 12,
        uppercase: true,
        lowercase: true,
        digits: true,
        symbols: true,
        customCharset: "~",
        excludeAmbiguous: true
      });
      expect([...pw]).toHaveLength(12);
      expect([...pw].some((c) => UPPERCASE.includes(c))).toBe(true);
      expect([...pw].some((c) => LOWERCASE.includes(c))).toBe(true);
      expect([...pw].some((c) => DIGITS.includes(c))).toBe(true);
      expect([...pw].some((c) => SYMBOLS.includes(c))).toBe(true);
      expect(pw.includes("~")).toBe(true);
      expect([...pw].some((c) => AMBIGUOUS_CHARS.includes(c))).toBe(false);
    }

    // Legacy avoidAmbiguous alias also respected
    const noAmbig = generatePassword({ length: 24, avoidAmbiguous: true });
    expect([...noAmbig].some((c) => AMBIGUOUS_CHARS.includes(c))).toBe(false);

    // Entropy estimator remains consistent
    expect(estimatePasswordEntropyBits(DEFAULT_PASSWORD_OPTIONS)).toBeGreaterThanOrEqual(120);

    // Rejects invalid bounds and empty charsets
    expect(() => generatePassword({ length: 7 })).toThrow();
    expect(() => generatePassword({ length: 129 })).toThrow();
    expect(() =>
      generatePassword({
        length: 12,
        uppercase: false,
        lowercase: false,
        digits: false,
        symbols: false
      })
    ).toThrow();
    expect(() =>
      generatePassword({
        length: 12,
        uppercase: false,
        lowercase: false,
        digits: false,
        symbols: false,
        customCharset: "0O1lI",
        excludeAmbiguous: true
      })
    ).toThrow();
  });

  it("generates Diceware passphrases across word counts, separators, cases, and affixes", () => {
    const wordlistSet = new Set(EFF_WORDLIST);

    // Backward-compatible positional signature
    const compat = generatePassphrase(5, ".");
    expect(compat.split(".")).toHaveLength(5);
    for (const w of compat.split(".")) {
      expect(wordlistSet.has(w)).toBe(true);
    }

    // All 4 WordCase modes + affixes
    for (const wordCase of ["lower", "title", "upper", "randomWord"] as const) {
      const phrase = generatePassphrase({
        words: 5,
        separator: ".",
        case: wordCase,
        includeNumber: true,
        includeSymbol: true
      });
      const parts = phrase.split(".");
      expect(parts).toHaveLength(5);
      expect(/[0-9]/.test(phrase)).toBe(true);
      expect([...phrase].some((ch) => PASSPHRASE_SYMBOLS.includes(ch))).toBe(true);
      if (wordCase === "lower") {
        expect(parts.every((p) => p === p.toLowerCase())).toBe(true);
      } else if (wordCase === "upper") {
        expect(parts.every((p) => p === p.toUpperCase())).toBe(true);
      } else if (wordCase === "title") {
        expect(parts.every((p) => /^[A-Z][a-z]+/.test(p))).toBe(true);
      } else if (wordCase === "randomWord") {
        expect(/[A-Z]/.test(phrase)).toBe(true);
        expect(/[a-z]/.test(phrase)).toBe(true);
      }
      for (const part of parts) {
        const clean = part.replace(/[^A-Za-z]/g, "").toLowerCase();
        expect(wordlistSet.has(clean)).toBe(true);
      }
    }

    // Strength calculation matches 12 bits/word + casing/affix bonuses
    const base6 = passphraseConfigStrength({
      words: 6,
      separator: "-",
      case: "lower",
      includeNumber: false,
      includeSymbol: false
    });
    expect(Math.round(base6.effectiveBits)).toBe(72);
    expect(base6.level).toBe("good");

    const weak3 = passphraseConfigStrength({ words: 3 });
    expect(Math.round(weak3.effectiveBits)).toBe(36);
    expect(weak3.level).toBe("weak");

    expect(() => generatePassphrase({ words: 2 })).toThrow();
    expect(() => generatePassphrase({ words: 13 })).toThrow();
    expect(() => generatePassphrase({ words: 4, separator: "123456789" })).toThrow();
  });

  it("generates PINs and rejects identical or sequential patterns when avoidTrivial is enabled", () => {
    expect(isTrivialPin("0000")).toBe(true);
    expect(isTrivialPin("777777")).toBe(true);
    expect(isTrivialPin("1234")).toBe(true);
    expect(isTrivialPin("9876")).toBe(true);
    expect(isTrivialPin("7890")).toBe(true);
    expect(isTrivialPin("0987")).toBe(true);
    expect(isTrivialPin("4927")).toBe(false);
    expect(isTrivialPin("135792")).toBe(false);

    // Deterministically verify trivial draw is rejected and redrawn
    const spy = vi.spyOn(globalThis.crypto, "getRandomValues");
    const draws = [1, 2, 3, 4, 4, 9, 2, 7];
    let idx = 0;
    spy.mockImplementation((arr) => {
      const view = arr as Uint32Array;
      view[0] = draws[idx++] ?? 0;
      return arr;
    });
    try {
      expect(generatePin({ length: 4, avoidTrivial: true })).toBe("4927");
      expect(idx).toBe(8);
    } finally {
      spy.mockRestore();
    }

    for (let i = 0; i < 25; i += 1) {
      const pin = generatePin({ length: 6, avoidTrivial: true });
      expect(pin).toMatch(/^\d{6}$/);
      expect(isTrivialPin(pin)).toBe(false);
    }

    expect(() => generatePin({ length: 3 })).toThrow();
    expect(() => generatePin({ length: 17 })).toThrow();
  });

  it("generates Hex, unpadded Base64URL, and RFC 4122 UUID v4 API tokens with optional prefixes", () => {
    const hexTok = generateApiToken({ format: "hex", byteLen: 32, prefix: "dern_" });
    expect(hexTok.startsWith("dern_")).toBe(true);
    expect(hexTok.slice(5)).toMatch(/^[0-9a-f]{64}$/);

    const b64Tok = generateApiToken({ format: "base64Url", byteLen: 24, prefix: null });
    expect(b64Tok).toMatch(/^[A-Za-z0-9_-]{32}$/);
    expect(b64Tok.includes("=")).toBe(false);

    const uuid = generateApiToken({ format: "uuidV4", byteLen: 16, prefix: "id_" });
    expect(uuid.startsWith("id_")).toBe(true);
    const core = uuid.slice(3);
    expect(core).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);

    expect(() => generateApiToken({ format: "hex", byteLen: 15 })).toThrow();
    expect(() => generateApiToken({ format: "base64Url", byteLen: 65 })).toThrow();
    expect(() => generateApiToken({ format: "hex", byteLen: 16, prefix: "bad prefix" })).toThrow();
  });

  it("scores weak patterns (dictionary, leet, walks, repeats, sequences) vs strong secrets accurately", () => {
    expect(measureStrength("aaaaaaaaaaaa").level).toBe("weak");
    expect(measureStrength("123456789012").level).toBe("weak");
    expect(measureStrength("qwertyuiop12").level).toBe("weak");
    expect(measureStrength("password").level).toBe("weak");
    expect(measureStrength("P@ssw0rd!").level).toBe("weak");
    expect(measureStrength("P@ssw0rd!").issues).toContain("commonDictionaryWord");
    expect(measureStrength("myQwerty!99").issues).toContain("keyboardWalk");
    expect(measureStrength("xxxx9999abcd").issues).toContain("repeatedPattern");
    expect(measureStrength("myAbcd1234!X").issues).toContain("sequentialPattern");
    expect(auditPassword("ééqwerty🔐").issues).toContain("keyboardWalk");
    expect(auditPassword("ééqwerty🔐").length).toBe(9);

    expect(measureStrength("k9$mP2!vQ8#zR4@nL7^w").level).toBe("strong");

    const genStrong = generateSecret({ kind: "password" });
    expect(genStrong.strength.level).toBe("strong");
    const genPin = generateSecret({ kind: "pin", options: { length: 6, avoidTrivial: true } });
    expect(genPin.strength.level).toBe("weak");
    const genToken = generateSecret({ kind: "apiToken" });
    expect(genToken.strength.level).toBe("strong");
    expect(genToken.strength.effectiveBits).toBe(256);
  });
});
