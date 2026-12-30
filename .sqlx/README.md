Empty metadata is intentional: all queries use runtime `sqlx::query` / `sqlx::query_as`, so there is no compile-time macro query metadata to record. `placeholder` keeps the directory present for the CI `Verify sqlx offline metadata` check, which is fail-closed while any product crate depends on `sqlx`.

