import type { LabelHue } from "../theme/palette.ts";
import type { To } from "./internal/Press.ts";
import type { IconName } from "./icons.ts";

export type { IconName, LabelHue, To };

export type Tone = "neutral" | "info" | "success" | "warning" | "danger";

/** What state a pull request, an issue, a build or a task is in. */
export type Status = "open" | "draft" | "waiting" | "running" | "passed" | "failed" | "landed" | "closed" | "issue" | "todo";

/** One choice in a Select, Combobox, Picker or RadioGroup. */
export interface Option<V extends string = string> {
	value: V;
	label: string;
	/** A second line under the label. */
	description?: string;
	/** A colour dot in a label hue. */
	hue?: LabelHue;
	/** An avatar, for a person or an org. */
	avatar?: { name: string; src?: string };
	icon?: IconName;
	disabled?: boolean;
	/** Groups options under a heading, in the order the groups first appear. */
	group?: string;
	/** Extra words the search matches besides the label and value. */
	keywords?: string[];
}

/** One entry in a Menu built from data. */
export type MenuEntry =
	| {
			kind?: "item";
			label: string;
			icon?: IconName;
			shortcut?: string[];
			danger?: boolean;
			disabled?: boolean;
			/** Shown as a check when set. */
			checked?: boolean;
			to?: To;
			href?: string;
			onSelect?: (event: Event) => void;
	  }
	| { kind: "separator" }
	| { kind: "label"; label: string };

/** A place a JumpMenu can take you. */
export interface JumpItem {
	value: string;
	label: string;
	/** A quieter word at the end: a project's group. */
	meta?: string;
	to?: To;
	href?: string;
	keywords?: string[];
}

/** Options in groups, keeping the order each group first appears. */
export const groupOptions = <O extends { group?: string }>(options: readonly O[]): { group?: string; options: O[] }[] => {
	const groups: { group?: string; options: O[] }[] = [];
	for (const option of options) {
		let group = groups.find((g) => g.group === option.group);
		if (!group) groups.push((group = { group: option.group, options: [] }));
		group.options.push(option);
	}
	return groups;
};

/** Whether every word typed is in what an option says, in any order. */
export const matches = (option: { value: string; label: string; description?: string; meta?: string; keywords?: string[] }, query: string): boolean => {
	const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
	if (!words.length) return true;
	const haystack = [option.label, option.value, option.description ?? "", option.meta ?? "", ...(option.keywords ?? [])].join(" ").toLowerCase();
	return words.every((w) => haystack.includes(w));
};
