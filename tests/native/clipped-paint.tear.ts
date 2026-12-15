import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { pixels } from "../preview-png";
import { renderFrame } from "./camera-frame";

type Action = { fov: number; red: boolean };
const camera = host<undefined, Action, boolean>({
  open: () => undefined,
  act(_, { fov, red }) {
    const color = red ? "(1,0,0)" : "(0,0,1)";
    const rail = `rail = box(1,4,0.25,at=(0,1,-0.5)) | vcolor(low=${color},high=${color})`;
    const at = pixels(renderFrame(rail, fov));
    // Interior of the top face, which crosses the near plane.
    return [88, 96, 104].every(x => {
      const rgb = at(x, 104);
      const r = rgb >> 16, b = rgb & 255;
      return red ? r > 2 * b : b > 2 * r;
    });
  },
});

export default test<Action, undefined, { camera: typeof camera }>({
  id: "clipped-paint",
  hosts: { camera },
  maxSteps: 1,
  choices: () => [42, 60, 72].flatMap(fov =>
    [true, false].map(red => choice<Action>({ fov, red }))),
  act(w, a) { w.hosts.camera.send(a); },
  reply(_w, _event, ok) { expect(ok, "retain-clipped-paint").toEqual(true); },
});
