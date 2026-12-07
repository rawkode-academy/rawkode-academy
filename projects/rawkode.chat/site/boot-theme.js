// Applies the stored theme before first paint (same as Waddle's ThemeRestore),
// so the page never flashes the night theme.
(function () {
	try {
		var theme = localStorage.getItem("waddle:theme");
		if (theme === "daylight" || (theme === "system" && matchMedia("(prefers-color-scheme: light)").matches)) {
			document.documentElement.setAttribute("data-theme", "daylight");
		}
	} catch (e) {}
})();
