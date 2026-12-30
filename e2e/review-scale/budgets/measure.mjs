// Reports one figure the suite's run recorded: `measure.mjs <figure> [recording]`, by
// default the one that run leaves in this checkout. It measures nothing, and a missing or
// unreadable recording is an error, never a figure.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { report } from "@onebudgetspec/sdk";

const recordedHere = fileURLToPath(new URL("../../../dist/telemetry/review-scale.json", import.meta.url));
const [figure, recording = recordedHere] = process.argv.slice(2);
const rerun = "run the review-scale-e2e project's test target, which records it";
if (!figure || !recording) {
  console.error("measure: usage: measure.mjs <figure> [recording]");
  process.exit(2);
}
let recorded;
try {
  recorded = JSON.parse(readFileSync(recording, "utf8"))[figure];
} catch (error) {
  console.error(`measure: ${recording} is not a readable recording (${error.message}): ${rerun}`);
  process.exit(1);
}
if (!Number.isFinite(recorded?.value) || recorded.value < 0 || typeof recorded.detail !== "string") {
  console.error(`measure: ${recording} holds no ${figure} with its breakdown: ${rerun}`);
  process.exit(1);
}
report(recorded.value, recorded.detail);
console.log(`${figure}: ${recorded.value.toFixed(2)}; ${recorded.detail}`);
