-- When starting the day, the user can put all categories in order instead of picking one to come
-- first. The order is a JSON list of category names; NULL means the order in the config.
ALTER TABLE day RENAME COLUMN focus_category TO priority;
UPDATE day SET priority = json_array(priority) WHERE priority IS NOT NULL;
