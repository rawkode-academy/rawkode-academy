/**
 * The panels an entity's page shows beside it (`entity.panel:<kind>`), handed by the page to
 * a document's `split`, which shows them at the end of its aside rather than in a column of
 * their own.
 */

import type { Component, InjectionKey } from "vue";

export const pagePanelsKey: InjectionKey<Component | null> = Symbol("page-panels");
