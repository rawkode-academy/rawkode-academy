<script setup lang="ts">
/**
 * Where toasts from `notify()` show: bottom right, newest last, swipe or Escape to dismiss.
 * Mount once, in the app shell. F8 moves focus to the toasts.
 */
import { ToastAction, ToastClose, ToastDescription, ToastProvider, ToastRoot, ToastTitle, ToastViewport } from "reka-ui";
import { toast } from "styled-system/recipes";
import { dismiss, toasts } from "../../lib/toast.ts";
import Icon from "../ui/Icon.vue";
import Button from "./Button.vue";
import IconButton from "./IconButton.vue";

const ICON = { neutral: "info", info: "info", success: "check", warning: "alert", danger: "alert" } as const;
</script>

<template>
	<ToastProvider swipe-direction="right" label="Notifications">
		<ToastRoot
			v-for="t in toasts"
			:key="t.id"
			:class="toast({ tone: t.tone }).root"
			:duration="t.duration"
			:type="t.tone === 'danger' ? 'foreground' : 'background'"
			@update:open="(open: boolean) => !open && dismiss(t.id)"
		>
			<Icon :name="ICON[t.tone]" :size="16" :class="toast({ tone: t.tone }).icon" />
			<div style="flex: 1; min-width: 0">
				<ToastTitle v-if="t.title" :class="toast().title">{{ t.title }}</ToastTitle>
				<ToastDescription :class="t.title ? toast().description : toast().title">{{ t.message }}</ToastDescription>
				<ToastAction v-if="t.action" :alt-text="t.action.label" as-child :class="toast().action">
					<Button size="xs" @click="t.action.run()">{{ t.action.label }}</Button>
				</ToastAction>
			</div>
			<ToastClose as-child><IconButton icon="x" label="Dismiss" size="xs" no-tooltip /></ToastClose>
		</ToastRoot>
		<ToastViewport :class="toast().viewport" />
	</ToastProvider>
</template>
