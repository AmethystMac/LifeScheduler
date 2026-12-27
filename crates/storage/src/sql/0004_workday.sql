-- Working from home and coming home from the office are now both a workday, which has an evening
-- once work is over. SQLite can't change a CHECK, so the table is built again.
CREATE TABLE new_day (
  logical_date   TEXT PRIMARY KEY,
  day_type       TEXT NOT NULL CHECK (day_type IN ('workday','weekend','day_off')),
  priority       TEXT,                    -- JSON list of category names; NULL = the config's order
  started_at     INTEGER NOT NULL,
  work_ended_at  INTEGER                  -- workdays only: when work was over, NULL until then
);
INSERT INTO new_day (logical_date, day_type, priority, started_at, work_ended_at)
SELECT logical_date,
       CASE WHEN day_type IN ('wfh','evening') THEN 'workday' ELSE day_type END,
       priority,
       started_at,
       CASE day_type WHEN 'evening' THEN started_at ELSE work_ended_at END
FROM day;
DROP TABLE day;
ALTER TABLE new_day RENAME TO day;
