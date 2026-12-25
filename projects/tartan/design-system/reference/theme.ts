import { computed, ref, watchEffect } from "vue";

/** Light, dark, or whatever the system says. Kept for next time where the browser allows. */
export type Theme = "system" | "light" | "dark";
const read = (): Theme => {
	try {
		const saved = localStorage.getItem("tartan-theme");
		return saved === "light" || saved === "dark" ? saved : "system";
	} catch {
		return "system";
	}
};
export const theme = ref<Theme>(read());
const media = matchMedia("(prefers-color-scheme: dark)");
const system = ref(media.matches);
media.addEventListener("change", (event) => (system.value = event.matches));
export const dark = computed(() => (theme.value === "system" ? system.value : theme.value === "dark"));

watchEffect(() => {
	document.documentElement.dataset.theme = dark.value ? "dark" : "light";
	try {
		localStorage.setItem("tartan-theme", theme.value);
	} catch {
		// Private windows may refuse; the choice then lasts as long as the page.
	}
});
