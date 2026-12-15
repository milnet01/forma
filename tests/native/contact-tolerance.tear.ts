// Build with cargo build --release -p sculta-cli before running this native model.
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { choice, expect, host, test } from "@anomaly/tear/mbt";

const cli = fileURLToPath(new URL("../../target/release/sculta", import.meta.url));
type Action = { op: "general" | "mechanical" | "print"; far: boolean };
const lint = host<undefined, Action, string>({
  open: () => undefined,
  act(_, { op, far }) {
    const help = execFileSync(cli, ["--help"], { encoding: "utf8" });
    // The gap is between the two profile thresholds for this pair of unit boxes.
    const input = "a = box(1,1,1)\nb = box(1,1,1) | move(1.001,0,0)\n"
      + (far ? "c = box(1,1,1) | move(50,0,0)\n" : "");
    const report = JSON.parse(execFileSync(cli, ["lint", "--json", "--profile", op, "-"],
      { input, encoding: "utf8" }));
    const near = report.contacts.some((c: { kind: string }) => c.kind === "NearGap");
    if (near !== (op !== "general")) return "unexpected gap classification";
    const option = help.split("KEY OPTIONS:")[1]?.split("--contact-tolerance")[1]?.split("--report-disjoint")[0] ?? "";
    return ["3e-4", "5e-4", "pair", "mechanical", "print"].every(s => option.includes(s)) ? "ok" : option.trim();
  },
  close() {},
});

export default test<Action, undefined, { lint: typeof lint }>({
  id: "contact-tolerance",
  hosts: { lint },
  maxSteps: 1,
  choices: () => (["general", "mechanical", "print"] as const).flatMap(op =>
    [true, false].map(far => choice<Action>({ op, far }))),
  act(w, a) { w.hosts.lint.send(a); },
  reply(_w, _event, result) { expect(result, "contact-tolerance-help").toEqual("ok"); },
});
