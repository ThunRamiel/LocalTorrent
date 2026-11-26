// One command for all project checks: `npm run check`. Stops at the first failure.
import { execSync } from "node:child_process";

const steps = [
  ["rust fmt", "cargo fmt --all --check"],
  ["rust clippy", "cargo clippy --workspace --all-targets -- -D warnings"],
  ["rust tests", "cargo test --workspace"],
  ["ts typecheck", "npm --prefix ui run typecheck"],
  ["ui tests", "npm --prefix ui test"],
];

for (const [name, cmd] of steps) {
  console.log(`\n== ${name}: ${cmd}`);
  try {
    execSync(cmd, { stdio: "inherit" });
  } catch {
    console.error(`\nFAILED: ${name}`);
    process.exit(1);
  }
}
console.log("\nAll checks passed.");
