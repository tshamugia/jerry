-- #54. The names a job's sources get at its destination, as `sources` keeps paths (each ended by
-- a 0 unit), one for each source in order: Duplicate's `name (copy).ext`. NULL: they keep their
-- own names. A Duplicate that a Jerry didn't finish resumes into the copy it began.
ALTER TABLE transfer_journal ADD COLUMN names BLOB;
