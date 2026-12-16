# Changelog

## v0.10.6 (2026-12-16)

Fixes for problems found in an end-to-end test of the v0.10.5 Full Offline bundle on Windows 11.

### Fixed
- **Lens showed untranslated text.** With the bundled Qwen3-0.6B engine, the batched OCR translation
  request often came back as the input array unchanged, and it was accepted as the translation.
  Lines returned unchanged are now detected and retranslated one at a time (4 in parallel).
  A line in a script the target language does not use (for example Chinese when translating to
  English) is always retried; same-script lines are retried when most of the batch came back
  unchanged. Failed (echoed) translations are no longer cached.
- **Two copies could run at once.** A second launch started a second app and a second
  `llama-server` (~890 MB). BabelLens is now single-instance: launching it again focuses the open window.
- **Orphaned translation engine.** If BabelLens was killed or crashed, `llama-server.exe` kept
  running. On Windows the engine now runs in a Job Object that the OS closes with the app.
- **Picking a window in Lens changed the audio source.** Listen and Conversation silently switched
  to that app's audio. This is now off by default and has a visible toggle in
  Preferences → Vision ("Lock audio to the Lens window"); when on, the toast says so.
  Existing settings files had the old default saved, so a one-time migration turns it off on
  first start of v0.10.6; turning it back on afterwards is kept.
- **OCR noise.** Window-chrome fragments such as `X`, `□`, `+3` or `|` are dropped before they
  are shown or translated. Single CJK characters are kept.
- **Model recommendation too conservative.** The tier was chosen from the RAM free at that moment,
  so a busy 32 GB / 16-core / 16 GB GPU machine was offered the lightest stack. The tier now comes
  from the hardware, and low free memory lowers it by one step at most.
- **Snip gave no feedback outside Lens.** Snipping from Listen or Conversation now opens Lens and
  reports how many lines were read.
- **Toasts covered the header buttons** (and swallowed a click on "Snip Once"). They now appear at
  the bottom and let clicks through.
- Lens results are labelled with the window or display they came from instead of "Screen".
- The Local Server URL field is read-only with a note: BabelLens manages that engine and its port,
  so a typed URL was ignored.
- Two English strings in Preferences are now translated in all 12 interface languages.
- `packaging/README-OFFLINE.txt` added; the v0.10.5 bundle's readme still said v0.7.0.

### Known limitations
- Translation quality of the bundled 0.6B model is limited (meaning errors in JA→EN, dropped
  clauses). Pick HY-MT1.5 1.8B or Qwen3 4B in Preferences → Models for better results.
- PaddleOCR v5 mobile may read Cyrillic as mixed Cyrillic/Latin.
