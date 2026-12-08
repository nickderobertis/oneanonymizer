// Checks this tree's host-variable budgets the way the gate holds them: over is a warning,
// because a wall clock on a shared machine varies too much to refuse on, while an errored
// measurement or an invalid file still fails.
import { spawnSync } from "node:child_process";

const check = spawnSync("bunx", ["onebudgetspec", "check", "budgets.yaml", "--label", "host-variable"], {
  stdio: "inherit",
  shell: process.platform === "win32",
});
if (check.error) {
  console.error(`check-host: cannot run onebudgetspec (${check.error.message}). Next: run just bootstrap`);
  process.exit(2);
}
if (check.status === 1) {
  console.error("check-host: warning: a host-variable budget is over (reading above); the check still passes.");
  process.exit(0);
}
process.exit(check.status ?? 2);
