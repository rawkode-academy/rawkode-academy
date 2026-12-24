/**
 * A review of a pull request while it is written. Its parts are apart on the page: the
 * specification takes answers and comments where they belong, and a panel beside it sends them.
 * Until then the draft lives in this browser, one for each pull request.
 */

import { reactive, watch } from "vue";
import type { ReviewDraftNode, ReviewNote, SaidNote } from "./tartan-ui.ts";

/** Where a comment belongs: a file and the headings above the text. */
export interface Place {
	path: string;
	headings: string[];
}
/** An open decision that waits for an answer. */
export interface Question extends Place {
	question: string;
	suggested: string;
}

interface Drafted extends ReviewNote {
	/** The commit it was written about. */
	sha: string;
}
export interface Draft {
	/** Words about the whole. */
	body: string;
	/** Answers and comments by [`placeKey`]. */
	notes: Record<string, Drafted>;
}

export interface ReviewSession {
	draft: Draft;
	/** What the panel offers; null while there is none, when nothing can be written. */
	node: ReviewDraftNode | null;
	/** The open decisions that the specification shows; null until it is read. */
	questions: Question[] | null;
}

const KEY = "tartan.review.v1:";
export const placeKey = (place: Place, question = ""): string => JSON.stringify([place.path, place.headings, question]);

const empty = (): Draft => ({ body: "", notes: {} });
const isEmpty = (draft: Draft) => !draft.body.trim() && !Object.values(draft.notes).some((note) => note.body.trim());

const load = (key: string): Draft => {
	try {
		const kept = JSON.parse(localStorage.getItem(key) ?? "null") as Partial<Draft> | null;
		if (typeof kept?.body === "string" && kept.notes && typeof kept.notes === "object") return kept as Draft;
	} catch {
		// Not readable: start again.
	}
	return empty();
};

const sessions = new Map<string, ReviewSession>();

/** The review of pull request `id` that the viewer is writing. */
export const reviewSession = (org: string, repo: string, id: string): ReviewSession => {
	const key = `${KEY}${org}/${repo}/${id}`;
	const known = sessions.get(key);
	if (known) return known;
	const session = reactive<ReviewSession>({ draft: load(key), node: null, questions: null });
	watch(() => session.draft, (draft) => {
		try {
			if (isEmpty(draft)) localStorage.removeItem(key);
			else localStorage.setItem(key, JSON.stringify(draft));
		} catch {
			// No storage: the draft lasts as long as the page.
		}
	}, { deep: true });
	sessions.set(key, session);
	return session;
};

/** Writes, or with an empty `body` takes back, a comment or an answer. */
export const write = (session: ReviewSession, place: Place, body: string | null, question?: string): void => {
	const key = placeKey(place, question);
	if (body === null) delete session.draft.notes[key];
	else session.draft.notes[key] = {
		kind: question === undefined ? "comment" : "answer",
		body,
		path: place.path,
		headings: [...place.headings],
		...(question === undefined ? {} : { question }),
		sha: session.node?.sha ?? "",
	};
};
export const written = (session: ReviewSession, place: Place, question?: string): string | null =>
	session.draft.notes[placeKey(place, question)]?.body ?? null;

const samePlace = (a: ReviewNote, place: Place) => a.path === place.path && JSON.stringify(a.headings ?? []) === JSON.stringify(place.headings);
/** What was said before at a place, or in answer to its question. */
export const saidAt = (session: ReviewSession, place: Place, question?: string): SaidNote[] =>
	(session.node?.notes ?? []).filter((note) => note.question === question && samePlace(note, place));

/** The answer a question has: the one being written, else the last one given. */
export const answerTo = (session: ReviewSession, q: Question): string | null =>
	written(session, q, q.question) ?? saidAt(session, q, q.question).at(-1)?.body ?? null;
export const unanswered = (session: ReviewSession): Question[] =>
	(session.questions ?? []).filter((q) => !answerTo(session, q)?.trim());
/** Answers each question that has no answer yet with what was suggested. */
export const takeSuggestions = (session: ReviewSession): void => {
	for (const q of unanswered(session)) write(session, q, q.suggested, q.question);
};

/** What is ready to send, in the order it was written. Answers to questions that are gone aren't. */
export const outgoing = (session: ReviewSession): { body: string; notes: ReviewNote[] } => {
	const asked = session.questions && new Set(session.questions.map((q) => placeKey(q, q.question)));
	return {
		body: session.draft.body.trim(),
		notes: Object.entries(session.draft.notes)
			.filter(([key, note]) => note.body.trim() && !(note.kind === "answer" && asked && !asked.has(key)))
			.map(([, { sha: _sha, ...note }]) => ({ ...note, body: note.body.trim() })),
	};
};
/** Whether the draft asks for something else than what is there. */
export const wantsChanges = (session: ReviewSession): boolean => {
	const { body, notes } = outgoing(session);
	return !!body || notes.some((note) => {
		if (note.kind === "comment") return true;
		const q = session.questions?.find((q) => placeKey(q, q.question) === placeKey(note as Place, note.question));
		return !q || q.suggested.trim() !== note.body;
	});
};
/** Whether something was written about another commit than the one under review. */
export const outdated = (session: ReviewSession): boolean =>
	Object.values(session.draft.notes).some((note) => !!note.sha && !!session.node && note.sha !== session.node.sha);

/** Starts again, once a review was sent. */
export const clearDraft = (session: ReviewSession): void => {
	Object.assign(session.draft, empty());
};
/** Forgets every session, for tests. */
export const resetSessions = (): void => sessions.clear();
