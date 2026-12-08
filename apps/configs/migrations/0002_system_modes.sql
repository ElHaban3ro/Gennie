CREATE TABLE system_modes (
    id INTEGER PRIMARY KEY CHECK(id=1),
    chat TEXT NOT NULL CHECK(chat='codex'),
    transcription TEXT NOT NULL CHECK(transcription='nemotron'),
    live TEXT NOT NULL CHECK(live IN ('codex','local'))
);
INSERT INTO system_modes VALUES (1,'codex','nemotron','codex');
DELETE FROM modules WHERE name IN ('decisions','reminders_plugin');
