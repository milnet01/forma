import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { pixels } from "../preview-png";
import { renderFrame } from "./camera-frame";

type Action = { middle: number; reverse: boolean };
const camera = host<undefined, Action, boolean>({
  open: () => undefined,
  act(_, { middle, reverse }) {
    const [low, high] = reverse ? ["(1,0,0)", "(0,0,1)"] : ["(0,0,1)", "(1,0,0)"];
    const wall = `wall = box(0.1,4,2,at=(1.05,${middle},0)) | vcolor(low=${low},high=${high},axis=y)`;
    const at = pixels(renderFrame(wall, 90, { width: 721, height: 480 }));
    // At x=1 the ray through this column hits the physical halfway point of the gradient.
    for (const y of [230, 240, 250]) {
      const rgb = at(360 + 240 / middle, y);
      const r = rgb >> 16, g = (rgb >> 8) & 255, b = rgb & 255;
      if (r + b <= 30 || g > 2 || Math.abs(r - b) > 2) return false;
    }
    return true;
  },
});
export default test<Action, undefined, { camera: typeof camera }>({
  id: "perspective-paint",
  hosts: { camera },
  maxSteps: 1,
  choices: () => [3, 4, 5, 6].flatMap(middle =>
    [true, false].map(reverse => choice<Action>({ middle, reverse }))),
  act(w, a) { w.hosts.camera.send(a); },
  reply(_w, _event, ok) { expect(ok, "paint-midpoint").toEqual(true); },
});
