# Codex 0.174 wire fixtures

The initialization fixture is derived from the installed 0.174.0 aarch64-apple-darwin executable using app-server generate-json-schema --experimental. Its paths and user agent are synthetic. It is not presented as a captured production response.

Real handshake and queue compatibility were exercised on Draco using the same executable and a disposable daemon-backed receiving thread. The live test submits only when RELAY_CODEX_TEST_SESSION explicitly selects the disposable session. Queue acceptance is reported separately from terminal-observed consumption and draft preservation. Runtime transcripts and review evidence belong on SWM-733, not in source fixtures.

# Codex 0.178 list fixtures

The `codex-0.178-*` list responses replay the two refusals that kept idle Codex sessions from being woken: a list response carrying `itemsRevision`, which Codex 0.178.0 added, and a thread history longer than two pages. Their shape follows the schema generated from Codex 0.177 with `app-server generate-json-schema --experimental`, plus `itemsRevision` as named in the refusal. Every id, cursor, timestamp, text and the `itemsRevision` value are synthetic. Page 3 holds the placeholder `RELAY_CLIENT_ID`, which a test replaces with the client message id of the batch it replays.
