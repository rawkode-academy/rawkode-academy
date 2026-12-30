import { fileURLToPath } from "node:url";
import { defineConfig, fontProviders } from "astro/config";
import cloudflare from "@astrojs/cloudflare";
import svelte from "@astrojs/svelte";

import tailwindcss from "@tailwindcss/vite";

// https://astro.build/config
export default defineConfig({
  site: "https://rawkode.news",
  output: "server",
  adapter: cloudflare({ imageService: "compile" }),
  integrations: [svelte()],
  server: {
    port: 4321,
  },
  vite: {
    ssr: {
      external: ["node:async_hooks"],
    },
    resolve: {
      alias: {
        "@": fileURLToPath(new URL("./src", import.meta.url)),
      },
    },
    plugins: tailwindcss(),
  },
  // The fonts are kept in src/assets/fonts (SIL OFL 1.1, licences alongside),
  // so a build needs no network and cannot silently fall back to system fonts.
  fonts: [
    {
      provider: fontProviders.local(),
      name: "Sora",
      cssVariable: "--font-sora",
      options: {
        variants: [
          {
            weight: "500",
            style: "normal",
            src: ["./src/assets/fonts/sora-latin-500-normal.woff2"],
          },
          {
            weight: "600",
            style: "normal",
            src: ["./src/assets/fonts/sora-latin-600-normal.woff2"],
          },
          {
            weight: "700",
            style: "normal",
            src: ["./src/assets/fonts/sora-latin-700-normal.woff2"],
          },
        ],
      },
    },
    {
      provider: fontProviders.local(),
      name: "IBM Plex Sans",
      cssVariable: "--font-ibm-plex-sans",
      options: {
        variants: [
          {
            weight: "400",
            style: "normal",
            src: ["./src/assets/fonts/ibm-plex-sans-latin-400-normal.woff2"],
          },
          {
            weight: "500",
            style: "normal",
            src: ["./src/assets/fonts/ibm-plex-sans-latin-500-normal.woff2"],
          },
          {
            weight: "600",
            style: "normal",
            src: ["./src/assets/fonts/ibm-plex-sans-latin-600-normal.woff2"],
          },
        ],
      },
    },
    {
      provider: fontProviders.local(),
      name: "Monaspace Neon",
      cssVariable: "--font-monaspace-neon",
      options: {
        variants: [
          {
            weight: "400",
            style: "normal" as const,
            src: ["./src/assets/fonts/monaspace-neon-latin-400-normal.woff2"],
          },
        ],
      },
    },
  ],
});
