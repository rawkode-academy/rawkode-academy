/** Works out where each day goes in the woven graph. Dates are UTC, weeks start on Monday. */
export interface Cloth {
	total: number;
	days: { date: string; week: number; weekday: number; weight: 1 | 2 | 3 | 4; said: string }[];
	months: { week: number; name: string }[];
}

const DAY = 86_400_000;

/** How thick a day's threads are: 1 or 2 changes, up to 7, up to 19, 20 or more. */
export const weightOf = (changes: number): 1 | 2 | 3 | 4 => (changes < 3 ? 1 : changes < 8 ? 2 : changes < 20 ? 3 : 4);

export const cloth = (changes: Record<string, number>, weeks: number, end: Date): Cloth => {
	const last = Date.UTC(end.getUTCFullYear(), end.getUTCMonth(), end.getUTCDate());
	const weekday = (new Date(last).getUTCDay() + 6) % 7;
	const start = last - (weekday + 7 * (weeks - 1)) * DAY;
	const month = new Intl.DateTimeFormat("en-GB", { month: "short", timeZone: "UTC" });
	const long = new Intl.DateTimeFormat("en-GB", { day: "numeric", month: "long", year: "numeric", timeZone: "UTC" });
	const made: Cloth = { total: 0, days: [], months: [] };
	let before = -1;
	for (let week = 0; week < weeks; week++) {
		// A month starts in the first week that ends in it.
		const sunday = new Date(start + (week * 7 + 6) * DAY);
		if (sunday.getUTCMonth() !== before) {
			before = sunday.getUTCMonth();
			made.months.push({ week, name: month.format(sunday) });
		}
		for (let day = 0; day < 7; day++) {
			const at = start + (week * 7 + day) * DAY;
			const date = new Date(at).toISOString().slice(0, 10);
			const count = at > last ? 0 : (changes[date] ?? 0);
			if (!count) continue;
			made.total += count;
			made.days.push({ date, week, weekday: day, weight: weightOf(count), said: `${count} ${count === 1 ? "change" : "changes"} on ${long.format(at)}` });
		}
	}
	return made;
};
