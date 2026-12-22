-- What the installation knows of each mirror, by its name in the settings.
CREATE TABLE mirrors (
    name TEXT PRIMARY KEY,
    -- The push that is running, if one is.
    job TEXT UNIQUE,
    -- The rest of what is shown, as JSON (`model::Record`).
    record TEXT NOT NULL,
    -- Per ref, the commit the mirror last confirmed, as JSON. Pushes with a lease rely on it.
    confirmed TEXT NOT NULL DEFAULT '{}'
);
