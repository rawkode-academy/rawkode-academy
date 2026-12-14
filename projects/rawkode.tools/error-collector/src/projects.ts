export const projects = {
	"1": { name: "rawkode-link", frame: "fetch" },
	"2": { name: "star-catcher", frame: "scheduled" },
} as const;
export type Project = keyof typeof projects;
export const types = [
	"Error",
	"TypeError",
	"RangeError",
	"SyntaxError",
	"ReferenceError",
] as const;
export function exceptionType(name: unknown) {
	return types.find((t) => t === name) ?? "Error";
}
export const mime = "application/x-sentry-envelope";
export function path(id: Project) {
	return `/api/${id}/envelope/`;
}
export function validRelease(value: unknown): value is string {
	return typeof value === "string" && /^[a-f0-9]{40}$/.test(value);
}
