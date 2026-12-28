-- Tasks of a plan that may be done at any time of the day. They have no start and end, so they
-- can't be a plan_block.
CREATE TABLE plan_anytime (
  id           INTEGER PRIMARY KEY,
  logical_date TEXT    NOT NULL,
  version      INTEGER NOT NULL,
  category     TEXT    NOT NULL,
  minutes      INTEGER NOT NULL,
  FOREIGN KEY (logical_date, version) REFERENCES plan(logical_date, version)
);
