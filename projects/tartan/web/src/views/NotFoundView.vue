<script setup lang="ts">
import { css } from "styled-system/css";
import { Button } from "../components/ds";
import EmptyState from "../components/ui/EmptyState.vue";

const page = css({ display: "grid", placeItems: "center", minH: "calc(100dvh - 14rem)", py: "8" });
const box = css({ w: "full", maxW: "xl" });
</script>

<template>
	<div :class="page">
		<div :class="box">
			<EmptyState icon="search" title="Page not found" description="Nothing lives at this address. It may have moved, or the link may be mistyped.">
				<Button to="/" variant="solid" icon="arrow-left">All groups</Button>
			</EmptyState>
		</div>
	</div>
</template>
