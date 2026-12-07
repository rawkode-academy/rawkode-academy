<script setup lang="ts">
import { DropdownMenuLabel } from "reka-ui";
import { menu } from "styled-system/recipes";
</script>

<template><DropdownMenuLabel :class="menu().label"><slot /></DropdownMenuLabel></template>
