-- Initial schema. All timestamps are UTC Unix seconds. `logical_date` is the local date
-- with the day-boundary cutoff, written as 'YYYY-MM-DD'.

-- One row per started day.
CREATE TABLE day (
  logical_date   TEXT PRIMARY KEY,
  day_type       TEXT NOT NULL CHECK (day_type IN ('wfh','evening','weekend','day_off')),
  focus_category TEXT,                    -- optional override chosen when starting the day
  started_at     INTEGER NOT NULL,
  work_ended_at  INTEGER                  -- WFH only: when the end of the workday was confirmed
);

-- What actually happened: merged runs of identical samples.
CREATE TABLE span (
  id            INTEGER PRIMARY KEY,
  logical_date  TEXT    NOT NULL,
  start_at      INTEGER NOT NULL,
  end_at        INTEGER NOT NULL,
  state         TEXT    NOT NULL CHECK (state IN
                  ('active','idle_counted','away','work_mode','device_off')),
  category      TEXT    NOT NULL,         -- config name, or Work/Away/Uncategorized/Device off
  exe           TEXT,                     -- e.g. 'firefox.exe' (NULL for away/device_off)
  title         TEXT,                     -- raw window title
  rule          TEXT                      -- which rule matched, for debugging
);
CREATE INDEX span_by_date     ON span(logical_date);
CREATE INDEX span_by_category ON span(logical_date, category);

-- Every plan the planner produced. A re-plan creates a new version; old versions are kept.
CREATE TABLE plan (
  logical_date TEXT    NOT NULL,
  version      INTEGER NOT NULL,
  created_at   INTEGER NOT NULL,
  reason       TEXT    NOT NULL,           -- 'day_start','work_mode_off','work_end','config_reload','manual'
  PRIMARY KEY (logical_date, version)
);
CREATE TABLE plan_block (
  id           INTEGER PRIMARY KEY,
  logical_date TEXT    NOT NULL,
  version      INTEGER NOT NULL,
  start_at     INTEGER NOT NULL,
  end_at       INTEGER NOT NULL,
  category     TEXT    NOT NULL,
  kind         TEXT    NOT NULL CHECK (kind IN ('task','allowance','meal','work','free')),
  notified_at  INTEGER,                    -- set once the block-start notification has been shown
  FOREIGN KEY (logical_date, version) REFERENCES plan(logical_date, version)
);

CREATE TABLE work_mode_session (
  id       INTEGER PRIMARY KEY,
  start_at INTEGER NOT NULL,
  end_at   INTEGER                         -- NULL while Work Mode is on
);

-- Lifecycle events; also used to label gaps as device_off.
CREATE TABLE system_event (
  id   INTEGER PRIMARY KEY,
  at   INTEGER NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('app_start','app_stop','suspend','resume',
                                     'lock','unlock','logon','logoff','config_reload'))
);

-- Requests from the UI process to the daemon.
CREATE TABLE command (
  id           INTEGER PRIMARY KEY,
  created_at   INTEGER NOT NULL,
  kind         TEXT    NOT NULL,           -- 'start_day','end_workday','replan', ...
  payload      TEXT    NOT NULL,           -- JSON
  processed_at INTEGER,
  error        TEXT
);

-- Kept forever; filled before raw spans are purged.
CREATE TABLE daily_summary (
  logical_date TEXT    NOT NULL,
  category     TEXT    NOT NULL,
  exe          TEXT    NOT NULL DEFAULT '',
  seconds      INTEGER NOT NULL,
  PRIMARY KEY (logical_date, category, exe)
);
