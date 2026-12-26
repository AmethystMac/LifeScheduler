-- A span is identified by when it starts: saving the same start again updates that span.
CREATE UNIQUE INDEX span_by_start ON span(start_at);
