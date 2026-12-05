# Codex 0.174 wire fixtures

The initialization fixture is derived from the installed 0.174.0 aarch64-apple-darwin executable using app-server generate-json-schema --experimental. Its paths and user agent are synthetic. It is not presented as a captured production response.

Real handshake and queue compatibility were exercised on Draco using the same executable and a disposable daemon-backed receiving thread. The live test submits only when RELAY_CODEX_TEST_SESSION explicitly selects the disposable session. Queue acceptance is reported separately from terminal-observed consumption and draft preservation. Runtime transcripts and review evidence belong on SWM-733, not in source fixtures.
