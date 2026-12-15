import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { pixels } from "../preview-png";
import { renderFrame } from "./camera-frame";

type Action = { distance: number; reverse: boolean };
const camera = host<undefined, Action, boolean>({
  open: () => undefined,
  act(_, { distance, reverse }) {
    const wall = 'box(0.14,10,2.7,at=(1.24,4,1.47)) | color(1,0,0)';
    const rail = 'box(0.12,7.5,0.54,at=(1.1,4.25,1.5)) | color(0,1,0)';
    const parts = reverse ? [rail, wall] : [wall, rail];
    const at = pixels(renderFrame(`a = ${parts[0]}\nb = ${parts[1]}`, 54, {
      width: 640, height: 360, eye: [0,2.5,1.5], target: [0,2.5 + distance,1.5],
    }));
    // All these rays hit the green rail before reaching the wall.
    for (const x of [500, 520, 540]) {
      const rgb = at(x, 180);
      if (((rgb >> 8) & 255) <= (rgb >> 16)) return false;
    }
    return true;
  },
});
export default test<Action, undefined, { camera: typeof camera }>({
  id: "rail-depth",
  hosts: { camera },
  maxSteps: 1,
  choices: () => [1, 4, 5, 6].flatMap(distance =>
    [true, false].map(reverse => choice<Action>({ distance, reverse }))),
  act(w, a) { w.hosts.camera.send(a); },
  reply(_w, _event, ok) { expect(ok, "rail-in-front").toEqual(true); },
});
