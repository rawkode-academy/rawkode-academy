Fingerprints of real videos, made by `fingerprintFile` in headless Chromium.

Six 8 second scenes (A to F; each an animated gradient with a title). `orig` is A B C D E F.
`edit` is A trimmed by 3s, B with a new lower third and a logo, C replaced by a different
scene, D unchanged, a new 6s scene G, E unchanged, and F cut to 4s. `recode` is `orig`
re-encoded at a third of the bitrate, to show compression noise isn't a change. They were
encoded as VP9 because Playwright's Chromium has no H.264 decoder.
