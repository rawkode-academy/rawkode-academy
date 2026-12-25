import { defineConfig } from "@pandacss/dev";
import library from "../panda.config.ts";

/** The library's own config, with the reference's styles read as well so none of them ship in the package. */
export default defineConfig({ ...library, include: ["../src/components/**/*.{ts,vue}", "./**/*.{ts,vue}"], outdir: "styled-system" });
