// Build with cargo build --release -p sculta-cli before running this model.
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { choice, expect, host, test } from "@anomaly/tear/mbt";

const cli = fileURLToPath(new URL("../../target/release/sculta", import.meta.url));
const limits = { general: [45, 200], mechanical: [25, 100], print: [20, 80] };
type Action = { profile: keyof typeof limits; middle: number; above: boolean };
const lint = host<undefined, Action, boolean>({
  open: () => undefined,
  act(_, { profile, middle, above }) {
    const length = limits[profile][middle >= 3 ? 1 : 0] + (above ? 0.25 : 0);
    const input = `p = box(1, ${middle}, ${length})`;
    const report = JSON.parse(execFileSync(cli, ["lint", "--json", "--profile", profile, "-"],
      { input, encoding: "utf8" }));
    return report.findings.some((f: { code: string }) => f.code === "EXTREME_ASPECT");
  },
});
export default test<Action, undefined, { lint: typeof lint }>({
  id: "aspect-profiles",
  hosts: { lint },
  maxSteps: 1,
  choices: () => (["general", "mechanical", "print"] as const).flatMap(profile =>
    [2.99, 3].flatMap(middle => [true, false].map(above => choice<Action>({ profile, middle, above })))),
  act(w, a) { w.hosts.lint.send(a); },
  reply(_w, { action }, warning) { expect(warning, "aspect-profile-limit").toEqual(action.above); },
});
