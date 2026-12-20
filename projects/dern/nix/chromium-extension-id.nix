# The ID Chromium gives an unpacked extension: the first 128 bits of SHA-256
# over its absolute path, in hex with the digits 0-f spelt a-p.
lib: path:
let
  hex = builtins.substring 0 32 (
    builtins.hashString "sha256" (builtins.unsafeDiscardStringContext (toString path))
  );
  digits = lib.stringToCharacters "0123456789abcdef";
  letters = lib.stringToCharacters "abcdefghijklmnop";
  toLetter = c: builtins.elemAt letters (lib.lists.findFirstIndex (d: d == c) 0 digits);
in
lib.concatMapStrings toLetter (lib.stringToCharacters hex)
