-- nexus-migration: id=0001 author=seed checksum=0dc34257a2b560fce42245dcd22d9849bccb8b7f910c00ef8e2644aac0b0eec1
CREATE TABLE IF NOT EXISTS users (
    id INTEGER PRIMARY KEY,
    email TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL
);
