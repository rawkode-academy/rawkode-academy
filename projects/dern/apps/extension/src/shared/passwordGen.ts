/**
 * Rejection-sampled CSPRNG password & passphrase generator (zero modulo bias).
 */

export interface PasswordGeneratorOptions {
  length: number;
  uppercase: boolean;
  lowercase: boolean;
  digits: boolean;
  symbols: boolean;
  avoidAmbiguous?: boolean;
}

export const DEFAULT_PASSWORD_OPTIONS: PasswordGeneratorOptions = {
  length: 20,
  uppercase: true,
  lowercase: true,
  digits: true,
  symbols: true,
  avoidAmbiguous: false
};

const UPPER = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const LOWER = "abcdefghijklmnopqrstuvwxyz";
const DIGITS = "0123456789";
const SYMBOLS = "!@#$%^&*()-_=+[]{}|;:,.<>?";
const AMBIGUOUS = new Set(["O", "0", "I", "1", "l"]);

const PASSPHRASE_WORDS = [
  "amber", "anchor", "apple", "arctic", "arrow", "aspen", "atlas", "aurora",
  "badge", "bamboo", "beacon", "berry", "bison", "bloom", "breeze", "bridge",
  "brook", "canyon", "cedar", "cipher", "cloud", "clover", "cobalt", "comet",
  "coral", "crane", "creek", "crest", "cypress", "dawn", "delta", "dune",
  "eagle", "echo", "ember", "emerald", "falcon", "fern", "fjord", "flame",
  "flint", "forest", "frost", "galaxy", "garden", "glacier", "granite", "grove",
  "harbor", "haven", "hazel", "horizon", "indigo", "island", "ivory", "jasper",
  "juniper", "kayak", "kestrel", "lagoon", "lantern", "larch", "laurel", "lemon",
  "lichen", "linden", "lotus", "lunar", "maple", "marble", "meadow", "mesa",
  "meteor", "mist", "monarch", "moss", "nebula", "nectar", "north", "oak",
  "oasis", "obsidian", "ocean", "olive", "onyx", "opal", "orbit", "orchid",
  "osprey", "otter", "palm", "panther", "pebble", "pelican", "pepper", "petal",
  "phoenix", "pine", "planet", "plume", "poplar", "prairie", "prism", "quartz",
  "quail", "rain", "raven", "redwood", "reef", "ridge", "river", "robin",
  "rowan", "ruby", "saffron", "sage", "salmon", "sand", "sapphire", "scarlet",
  "sequoia", "shadow", "shell", "sierra", "silver", "sky", "slate", "snow",
  "solar", "sparrow", "spruce", "star", "stone", "storm", "stream", "summit",
  "sunlit", "swift", "tamarack", "thistle", "thunder", "tiger", "timber", "topaz",
  "torrent", "trail", "tundra", "tulip", "umber", "valley", "velvet", "vernal",
  "violet", "walnut", "wave", "whisper", "willow", "wind", "winter", "wren",
  "zenith", "zephyr", "zinc", "zinnia"
];

function randomUint32(): number {
  const buf = new Uint32Array(1);
  globalThis.crypto.getRandomValues(buf);
  return buf[0] ?? 0;
}

export function randomIndex(maxExclusive: number): number {
  if (!Number.isInteger(maxExclusive) || maxExclusive <= 0) {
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

export function generatePassword(opts: Partial<PasswordGeneratorOptions> = {}): string {
  const merged: PasswordGeneratorOptions = { ...DEFAULT_PASSWORD_OPTIONS, ...opts };
  const length = Math.max(8, Math.min(128, Math.floor(merged.length)));

  const filterAmb = (chars: string): string =>
    merged.avoidAmbiguous ? [...chars].filter((c) => !AMBIGUOUS.has(c)).join("") : chars;

  const sets: string[] = [];
  if (merged.uppercase) sets.push(filterAmb(UPPER));
  if (merged.lowercase) sets.push(filterAmb(LOWER));
  if (merged.digits) sets.push(filterAmb(DIGITS));
  if (merged.symbols) sets.push(filterAmb(SYMBOLS));
  if (sets.length === 0) {
    sets.push(filterAmb(LOWER), filterAmb(DIGITS));
  }

  const combined = sets.join("");
  const chars: string[] = [];

  // Guarantee at least one character from each enabled class (when length permits)
  for (const set of sets) {
    if (chars.length < length) {
      chars.push(set[randomIndex(set.length)]!);
    }
  }
  while (chars.length < length) {
    chars.push(combined[randomIndex(combined.length)]!);
  }

  // Fisher-Yates shuffle with rejection-sampled indices
  for (let i = chars.length - 1; i > 0; i -= 1) {
    const j = randomIndex(i + 1);
    const tmp = chars[i]!;
    chars[i] = chars[j]!;
    chars[j] = tmp;
  }

  return chars.join("");
}

export function generatePassphrase(wordCount = 5, separator = "-"): string {
  const count = Math.max(3, Math.min(12, Math.floor(wordCount)));
  const words: string[] = [];
  for (let i = 0; i < count; i += 1) {
    words.push(PASSPHRASE_WORDS[randomIndex(PASSPHRASE_WORDS.length)]!);
  }
  return words.join(separator);
}

export function estimatePasswordEntropyBits(opts: PasswordGeneratorOptions): number {
  let pool = 0;
  if (opts.uppercase) pool += opts.avoidAmbiguous ? 24 : 26;
  if (opts.lowercase) pool += opts.avoidAmbiguous ? 25 : 26;
  if (opts.digits) pool += opts.avoidAmbiguous ? 8 : 10;
  if (opts.symbols) pool += SYMBOLS.length;
  if (pool === 0) pool = 36;
  return Math.round(opts.length * Math.log2(pool));
}
