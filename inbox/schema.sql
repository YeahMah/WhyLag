-- The files that users sent. They are deleted after 90 days.
CREATE TABLE IF NOT EXISTS files (
    code TEXT PRIMARY KEY,
    received INTEGER NOT NULL,
    size INTEGER NOT NULL,
    hash TEXT NOT NULL UNIQUE,
    doubts TEXT NOT NULL,
    body TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS files_received ON files (received);

-- How many files came on a day, from one sender or from all. A sender is a
-- hash that changes every day, never the internet address itself.
CREATE TABLE IF NOT EXISTS counts (
    day INTEGER NOT NULL,
    who TEXT NOT NULL,
    n INTEGER NOT NULL,
    PRIMARY KEY (day, who)
);
