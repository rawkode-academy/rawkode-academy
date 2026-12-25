<script setup lang="ts">
import { computed } from "vue";
import { type MenuEntry, notify, PageTools } from "@tartan/design-system";
import { create } from "./data/index.ts";
import { type Theme, theme } from "./theme.ts";

const choice = (label: string, value: Theme): MenuEntry => ({ label, checked: theme.value === value, onSelect: () => (theme.value = value) });
const you = computed<MenuEntry[]>(() => [
	{ label: "Component reference", icon: "puzzle", to: "/components" },
	{ kind: "separator" },
	{ kind: "label", label: "Appearance" },
	choice("Same as this device", "system"),
	choice("Light", "light"),
	choice("Dark", "dark"),
]);
</script>

<template>
	<PageTools :person="{ name: 'David Flanagan' }" :waiting="2" :inbox="{ to: '/' }" :create="create" :you="you" @search="(text) => text && notify(`Nothing to search in the reference. You looked for “${text}”.`)" />
</template>
