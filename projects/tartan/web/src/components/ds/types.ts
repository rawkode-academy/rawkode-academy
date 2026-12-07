/** Shared shapes for the Sett components. */
import type { IconName } from "../ui/Icon.vue";
import type { LabelHue } from "../../lib/hue.ts";

export type { IconName, LabelHue };

export type Tone = "neutral" | "info" | "success" | "warning" | "danger";

/** One choice in a Select or Combobox. */
export interface Option<V extends string = string> {
	value: V;
	label: string;
	/** A second line under the label. */
	description?: string;
	/** A colour dot in a label hue, for an option such as a status or a label. */
	hue?: LabelHue;
	/** An avatar, for an option that is a person or an org. */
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
			onSelect?: (event: Event) => void;
	  }
	| { kind: "separator" }
	| { kind: "label"; label: string };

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

/** Whether an option matches what was typed: every word in the label, value or keywords. */
export const matches = (option: Option, query: string): boolean => {
	const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
	if (!words.length) return true;
	const haystack = [option.label, option.value, option.description ?? "", ...(option.keywords ?? [])].join(" ").toLowerCase();
	return words.every((w) => haystack.includes(w));
};
