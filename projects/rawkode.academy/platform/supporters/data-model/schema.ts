import {
	integer,
	primaryKey,
	sqliteTable,
	text,
	uniqueIndex,
} from "drizzle-orm/sqlite-core";

// A supporter is active from started_at until ended_at (open-ended when null).
export const supportersTable = sqliteTable("supporters", {
	id: text("id").primaryKey(),
	name: text("name").notNull(),
	websiteUrl: text("website_url").notNull(),
	logoUrl: text("logo_url"),
	startedAt: integer("started_at", { mode: "timestamp" }).notNull(),
	endedAt: integer("ended_at", { mode: "timestamp" }),
});

export type Supporter = typeof supportersTable.$inferSelect;

// The technologies a supporter sponsors. A technology has at most one supporter.
export const supporterTechnologiesTable = sqliteTable(
	"supporter_technologies",
	{
		supporterId: text("supporter_id")
			.notNull()
			.references(() => supportersTable.id, { onDelete: "cascade" }),
		technologyId: text("technology_id").notNull(),
	},
	(table) => [
		primaryKey({ columns: [table.supporterId, table.technologyId] }),
		uniqueIndex("supporter_technologies_technology_idx").on(table.technologyId),
	],
);

// The show seasons a supporter is credited on. A supporter with no rows here
// is credited site-wide only. season_id is the season's id in the website's
// season record (e.g. "klustered-kodekloud-s1"); earlier seasons and episodes
// of the show are not covered unless listed.
export const supporterSeasonsTable = sqliteTable(
	"supporter_seasons",
	{
		supporterId: text("supporter_id")
			.notNull()
			.references(() => supportersTable.id, { onDelete: "cascade" }),
		showId: text("show_id").notNull(),
		seasonId: text("season_id").notNull(),
	},
	(table) => [primaryKey({ columns: [table.supporterId, table.seasonId] })],
);
