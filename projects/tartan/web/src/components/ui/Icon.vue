<script setup lang="ts">
/** A small stroked icon set drawn on a 24-unit grid. Decorative unless given a label. */

export type IconName =
	| "plus"
	| "x"
	| "check"
	| "chevron-right"
	| "chevron-down"
	| "arrow-left"
	| "refresh"
	| "settings"
	| "copy"
	| "sun"
	| "moon"
	| "monitor"
	| "repo"
	| "org"
	| "issue-open"
	| "issue-closed"
	| "board"
	| "alert"
	| "external"
	| "grip"
	| "search"
	| "puzzle"
	| "eye"
	| "eye-off"
	| "terminal"
	| "move"
	| "sidebar"
	| "inbox"
	| "sandbox"
	| "user"
	| "key"
	| "lock"
	| "logout"
	| "signature"
	| "download"
	| "code"
	| "file"
	| "folder"
	| "history"
	| "branch"
	| "pull"
	| "merged"
	| "change"
	| "tag"
	| "more"
	| "minus"
	| "bold"
	| "italic"
	| "strikethrough"
	| "link"
	| "list"
	| "list-ordered"
	| "list-task"
	| "quote"
	| "heading"
	| "info"
	| "chevron-up"
	| "chevrons-up-down"
	| "arrow-up"
	| "arrow-down"
	| "pencil"
	| "trash"
	| "filter"
	| "calendar"
	| "mention"
	| "comment"
	| "hash"
	| "text"
	| "toggle"
	| "money"
	| "circle-dashed"
	| "play";

const props = defineProps<{ name: IconName; size?: number; label?: string }>();

const paths: Record<IconName, string[]> = {
	plus: ["M12 5v14", "M5 12h14"],
	x: ["M6 6l12 12", "M18 6L6 18"],
	check: ["M5 12.5l4.5 4.5L19 7.5"],
	"chevron-right": ["M9.5 6l6 6-6 6"],
	"chevron-down": ["M6 9.5l6 6 6-6"],
	"arrow-left": ["M19 12H5", "M11 6l-6 6 6 6"],
	refresh: ["M20 11a8 8 0 1 0-2.3 5.7", "M20 5v6h-6"],
	settings: [
		"M4 7h10",
		"M18 7h2",
		"M4 17h4",
		"M12 17h8",
		"M16 5v4",
		"M10 15v4",
	],
	copy: ["M9 9h10v10H9z", "M5 15V5h10"],
	sun: [
		"M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8z",
		"M12 2v2",
		"M12 20v2",
		"M4.9 4.9l1.4 1.4",
		"M17.7 17.7l1.4 1.4",
		"M2 12h2",
		"M20 12h2",
		"M4.9 19.1l1.4-1.4",
		"M17.7 6.3l1.4-1.4",
	],
	moon: ["M20 14.5A8 8 0 0 1 9.5 4 8 8 0 1 0 20 14.5z"],
	monitor: ["M3 5h18v11H3z", "M8 20h8", "M12 16v4"],
	repo: ["M5 4.5A1.5 1.5 0 0 1 6.5 3H19v15H6.5A1.5 1.5 0 0 0 5 19.5z", "M5 19.5A1.5 1.5 0 0 0 6.5 21H19v-3"],
	org: ["M4 21V7l8-4 8 4v14", "M9 21v-5h6v5", "M9 10h.01", "M15 10h.01"],
	"issue-open": ["M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z", "M12 11a1 1 0 1 0 0 2 1 1 0 0 0 0-2z"],
	"issue-closed": ["M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z", "M8 12.5l2.5 2.5L16 9.5"],
	board: ["M4 4h16v16H4z", "M9.5 4v16", "M14.5 4v16"],
	alert: ["M12 3l9.5 17h-19z", "M12 10v4", "M12 17.5h.01"],
	external: ["M14 4h6v6", "M20 4l-9 9", "M18 14v6H4V6h6"],
	grip: ["M9 6h.01", "M15 6h.01", "M9 12h.01", "M15 12h.01", "M9 18h.01", "M15 18h.01"],
	search: ["M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14z", "M20 20l-4-4"],
	puzzle: [
		"M9 4h3a2 2 0 1 1 4 0h3v5a2 2 0 1 1 0 4v6h-6a2 2 0 1 0-4 0H4v-6a2 2 0 1 0 0-4V4z",
	],
	eye: ["M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z", "M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z"],
	"eye-off": ["M3 3l18 18", "M10.6 5.1A10 10 0 0 1 12 5c6.5 0 10 7 10 7a17 17 0 0 1-3 3.9", "M6.6 6.6C3.8 8.4 2 12 2 12s3.5 7 10 7a9.6 9.6 0 0 0 5.4-1.6", "M9.9 9.9a3 3 0 0 0 4.2 4.2"],
	terminal: ["M4 5h16v14H4z", "M8 10l2.5 2L8 14", "M13 14h3"],
	move: ["M5 12h14", "M15 8l4 4-4 4"],
	sidebar: ["M4 4h16v16H4z", "M9.5 4v16"],
	inbox: ["M3 13l3-8h12l3 8v6H3z", "M3 13h5l1.5 2.5h5L16 13h5"],
	sandbox: ["M4 20h16", "M6 20l2-8h8l2 8", "M12 12V4", "M12 4l5 3-5 2"],
	user: ["M12 4a4 4 0 1 0 0 8 4 4 0 0 0 0-8z", "M4 20a8 8 0 0 1 16 0"],
	key: ["M8 11a4 4 0 1 0 0 8 4 4 0 0 0 0-8z", "M11 13l9-9", "M17 7l3 3"],
	lock: ["M5 11h14v10H5z", "M8 11V7a4 4 0 0 1 8 0v4"],
	logout: ["M15 4h4v16h-4", "M10 8l-4 4 4 4", "M6 12h10"],
	signature: ["M4 17c3-6 5-9 6-7s-2 7 0 7 3-5 5-5 1 4 3 4 2-1 2-1", "M4 21h16"],
	download: ["M12 4v11", "M7 10l5 5 5-5", "M5 20h14"],
	code: ["M8 7l-5 5 5 5", "M16 7l5 5-5 5", "M13.5 4l-3 16"],
	file: ["M6 3h8l4 4v14H6z", "M14 3v4h4"],
	folder: ["M3 6.5A1.5 1.5 0 0 1 4.5 5H9l2 2.5h8.5A1.5 1.5 0 0 1 21 9v9.5a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 18.5z"],
	history: ["M3.5 12a8.5 8.5 0 1 0 2.5-6", "M3 4v4h4", "M12 8v4.5l3 2"],
	branch: ["M7 4v12", "M7 16a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z", "M17 4a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z", "M17 9c0 5-10 4-10 7"],
	pull: ["M6 3.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z", "M6 8.5v12", "M18 15.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z", "M18 15.5V9a3 3 0 0 0-3-3h-4", "M13 3.5L10.5 6 13 8.5"],
	merged: ["M6 3.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z", "M6 8.5v12", "M18 13.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z", "M6 8.5c0 4 4 7.5 9.5 7.5"],
	change: ["M12 3a3 3 0 1 0 0 6 3 3 0 0 0 0-6z", "M12 15a3 3 0 1 0 0 6 3 3 0 0 0 0-6z", "M12 9v6"],
	"more": ["M5 12h.01","M12 12h.01","M19 12h.01"],
	"minus": ["M5 12h14"],
	"bold": ["M7 5h6a3.5 3.5 0 0 1 0 7H7z","M7 12h7a3.5 3.5 0 0 1 0 7H7z"],
	"italic": ["M10 5h8","M6 19h8","M14 5l-4 14"],
	"strikethrough": ["M4 12h16","M16.5 7.5A4 3.5 0 0 0 12.5 5H11a3.5 3.5 0 0 0 0 7","M8 16.5a4 3.5 0 0 0 4 2.5h1a3.5 3.5 0 0 0 3.4-4.3"],
	"link": ["M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1","M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1"],
	"list": ["M9 6h11","M9 12h11","M9 18h11","M4.5 6h.01","M4.5 12h.01","M4.5 18h.01"],
	"list-ordered": ["M10 6h10","M10 12h10","M10 18h10","M4 5l1.5-1v5","M4 14.5a1.5 1.5 0 0 1 3 0c0 1.5-3 2.5-3 4h3"],
	"list-task": ["M4 5h4v4H4z","M4 15l2 2 3-3.5","M12 7h8","M12 16h8"],
	"quote": ["M5 6v12","M10 8h9","M10 12h9","M10 16h6"],
	"heading": ["M6 5v14","M18 5v14","M6 12h12"],
	"info": ["M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z","M12 11v5","M12 7.5h.01"],
	"chevron-up": ["M6 14.5l6-6 6 6"],
	"chevrons-up-down": ["M8 9l4-4 4 4","M8 15l4 4 4-4"],
	"arrow-up": ["M12 19V5","M6 11l6-6 6 6"],
	"arrow-down": ["M12 5v14","M6 13l6 6 6-6"],
	"pencil": ["M4 20h4L19 9a2.8 2.8 0 0 0-4-4L4 16z","M13.5 6.5l4 4"],
	"trash": ["M4 7h16","M10 11v6","M14 11v6","M6 7l1 13h10l1-13","M9 7V4h6v3"],
	"filter": ["M4 5h16l-6 7.5V19l-4 1.5v-8z"],
	"calendar": ["M4 6h16v14H4z","M4 10h16","M8 3v4","M16 3v4"],
	"mention": ["M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8z","M16 12v1.5a2.5 2.5 0 0 0 5 0V12a9 9 0 1 0-3.5 7.1"],
	tag: ["M3 12V4a1 1 0 0 1 1-1h8l9 9-9 9z", "M8 7.5a.5.5 0 1 0 0 1 .5.5 0 0 0 0-1z"],
	comment: ["M4 5h16v11H9l-5 4z"],
	hash: ["M5 9h15", "M4 15h15", "M10 4L8 20", "M16 4l-2 16"],
	text: ["M5 6h14", "M5 12h14", "M5 18h9"],
	toggle: ["M8 7h8a5 5 0 0 1 0 10H8A5 5 0 0 1 8 7z", "M16 10a2 2 0 1 0 0 4 2 2 0 0 0 0-4z"],
	money: ["M12 3v18", "M16.5 7.5C16 6 14.3 5 12 5c-2.8 0-4.5 1.4-4.5 3.3 0 4.2 9 2.3 9 6.6 0 1.9-1.8 3.1-4.5 3.1-2.5 0-4.3-1.1-4.8-2.8"],
	play: ["M7 4.5v15l12-7.5z"],
	"circle-dashed": ["M12 3a9 9 0 0 1 3.4.7", "M19.4 6.6a9 9 0 0 1 1.6 4", "M20.3 15.5a9 9 0 0 1-2.4 3.3", "M14.5 20.7a9 9 0 0 1-5 0", "M6.1 18.8a9 9 0 0 1-2.4-3.3", "M3 10.6a9 9 0 0 1 1.6-4", "M8.6 3.7A9 9 0 0 1 12 3"],
};

const filled = (name: IconName) => name === "grip" || name === "more";
</script>

<template>
	<svg
		:width="props.size ?? 16"
		:height="props.size ?? 16"
		viewBox="0 0 24 24"
		fill="none"
		stroke="currentColor"
		:stroke-width="filled(props.name) ? 3 : 1.9"
		stroke-linecap="round"
		stroke-linejoin="round"
		:role="props.label ? 'img' : undefined"
		:aria-label="props.label"
		:aria-hidden="props.label ? undefined : 'true'"
		focusable="false"
		style="flex-shrink: 0"
	>
		<path v-for="(d, i) in paths[props.name]" :key="i" :d="d" />
	</svg>
</template>
