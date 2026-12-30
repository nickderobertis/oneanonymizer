// Checks this tree's budgets the way the gate holds them: memory over its line fails, and a
// wall clock over its line only warns, because a shared machine's varies too much to refuse
// on. An errored measurement fails either way.
//
// The results are also saved where the Linux test job uploads its budget results, so the
// pull request's budget report, whose own job holds no recording, shows these readings.
import { spawnSync } from "node:child_process";

if (process.platform !== "linux") {
  console.log("check-host: the figures are recorded on Linux alone; nothing to check here");
  process.exit(0);
}

function check(saved, ...selection) {
  const run = spawnSync(
    "bunx",
    [
      "onebudgetspec",
      "check",
      "budgets.yaml",
      ...selection,
      "--save-results",
      `../../target/budget-results/${saved}`,
    ],
    { stdio: "inherit" },
  );
  if (run.error) {
    console.error(`check-host: cannot run onebudgetspec (${run.error.message}). Next: run just bootstrap`);
    process.exit(2);
  }
  return run.status ?? 2;
}

const memory = check("review-scale-memory.json", "--exclude-label", "host-variable");
const times = check("review-scale-times.json", "--label", "host-variable");
if (times === 1) {
  console.error("check-host: warning: a host-variable budget is over (reading above); it does not fail the check.");
}
process.exit(memory || (times === 1 ? 0 : times));
