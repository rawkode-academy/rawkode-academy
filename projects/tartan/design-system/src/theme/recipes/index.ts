import * as content from "./content.ts";
import * as controls from "./controls.ts";
import * as forge from "./forge.ts";
import * as overlays from "./overlays.ts";

const { button, field, badge, chip, switchControl, kbd, avatar, stepNumber, spinner, segmented, check } = controls;
const { menu, popover, tooltip, dialog, listbox, toast } = overlays;
const { card, tabs, formField, table, alert, emptyState, prose } = content;
const { page, place, tools, pageTitle, section, item, statusMark, fileList, code, steps, weave, facts, timeline, repoIcon, textLink } = forge;

export const recipes = { button, field, badge, chip, switchControl, kbd, avatar, stepNumber, spinner, tooltip, prose, statusMark, repoIcon, textLink };

export const slotRecipes = {
	segmented, check, menu, popover, dialog, listbox, toast, card, tabs, formField, table, alert, emptyState,
	page, place, tools, pageTitle, section, item, fileList, code, steps, weave, facts, timeline,
};
