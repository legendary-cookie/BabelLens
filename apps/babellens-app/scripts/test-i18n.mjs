import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const i18nPath = path.resolve(__dirname, "../src/i18n.ts");

const source = fs.readFileSync(i18nPath, "utf8");
const transpiled = ts.transpileModule(source, {
  compilerOptions: {
    module: ts.ModuleKind.ESNext,
    target: ts.ScriptTarget.ES2022,
  },
}).outputText;

const dataUrl = `data:text/javascript;base64,${Buffer.from(transpiled, "utf8").toString("base64")}`;
const mod = await import(dataUrl);

const { UI_LANGUAGES, DICTS, createTranslator } = mod;

assert.ok(Array.isArray(UI_LANGUAGES), "UI_LANGUAGES must be an array");
assert.equal(
  UI_LANGUAGES.length,
  12,
  `Expected 12 UI languages, got ${UI_LANGUAGES.length}`
);

const expectedCodes = ["en", "zh", "es", "fr", "ru", "ar", "ja", "ko", "de", "pt", "id", "vi"];
const actualCodes = UI_LANGUAGES.map((l) => l.code);
for (const code of expectedCodes) {
  assert.ok(actualCodes.includes(code), `Missing language in UI_LANGUAGES: ${code}`);
}

const unCodes = ["en", "zh", "es", "fr", "ru", "ar"];
for (const code of unCodes) {
  const entry = UI_LANGUAGES.find((l) => l.code === code);
  assert.equal(entry?.un, true, `UN language '${code}' must have un: true`);
}

const arEntry = UI_LANGUAGES.find((l) => l.code === "ar");
assert.equal(arEntry?.rtl, true, "Arabic ('ar') must have rtl: true");

const enDict = DICTS.en;
assert.ok(enDict && typeof enDict === "object", "English dictionary (DICTS.en) must exist");
const enKeys = Object.keys(enDict);
assert.ok(enKeys.length >= 60, `Expected at least 60 i18n keys, found ${enKeys.length}`);

const failures = [];
for (const { code } of UI_LANGUAGES) {
  const dict = DICTS[code];
  if (!dict) {
    failures.push(`Missing dictionary for '${code}'`);
    continue;
  }
  for (const key of enKeys) {
    const val = dict[key];
    if (typeof val !== "string" || val.trim().length === 0) {
      failures.push(`Missing or empty key '${key}' in '${code}'`);
    }
  }
  const { t, isRtl } = createTranslator(code);
  assert.equal(isRtl, code === "ar", `createTranslator('${code}').isRtl mismatch`);
  assert.equal(t("listen"), dict.listen, `createTranslator('${code}') lookup failed`);
}

if (failures.length > 0) {
  console.error("i18n parity check failed:\n" + failures.join("\n"));
  process.exit(1);
}

console.log(
  `PASS: All ${UI_LANGUAGES.length} languages (6 UN + 6 additional, ar RTL=true) have 100% parity across ${enKeys.length} keys.`
);
