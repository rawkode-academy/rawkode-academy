import type { Domain } from "../types";

// klustered.live is decommissioned; the public show now lives on the website.
// The bracket pages are disabled there, so schedule-style links land on the
// Season 1 section of the hub.
const SHOW = "https://rawkode.academy/shows/klustered";
const SEASON = `${SHOW}#season`;

const redirects: Domain = {
	defaultRedirect: SHOW,
	preserveQuery: true,
	redirects: {
		brackets: { to: SEASON },
		schedule: { to: SEASON },
		seasons: { to: SEASON },
		leaderboard: { to: SHOW },
		apply: { to: `${SHOW}/apply` },
		"schedule.ics": {
			to: "https://rawkode.academy/api/shows/klustered/schedule.ics",
		},
	},
};

export default redirects;
