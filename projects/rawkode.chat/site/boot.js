import { mount } from "/_waddle-chat/index.js";

// Waddle's static files (icons, call backgrounds, MediaPipe, service worker)
// are served from the site root, as on waddle.chat.
mount(document.getElementById("waddle"), {
	serverUrl: "https://waddle.rawkode.chat",
	assetBase: "/",
}).catch((error) => {
	console.error(error);
	document.getElementById("waddle").textContent = "Rawkode Chat could not start.";
});
