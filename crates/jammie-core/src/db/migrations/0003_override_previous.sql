-- v3: remember what a field held before the first manual edit, so reverting an override
-- restores it instead of leaving the edited value in place.
-- json {"value": <previous value>, "origin": <provenance or null>, ...}; NULL = unknown
-- (overrides recorded before this migration, or by enrichment).
ALTER TABLE field_overrides ADD COLUMN previous TEXT;
