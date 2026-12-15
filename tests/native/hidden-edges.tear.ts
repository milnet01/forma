import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { renderFrame } from "./camera-frame";

type Action = { fov: number; side: number };
const camera = host<undefined, Action, boolean[]>({
  open: () => undefined,
  act(_, { fov, side }) {
    // A box outside the image stretches the range of reciprocal depths.
    const scene = `wall = box(8,0.2,5,at=(0,5,0))
side = box(0.4,0.4,0.4,at=(${side},0,0))`;
    const wall = renderFrame(scene, fov);
    const matchesWall = (y: number) =>
      renderFrame(scene + `\ncube = box(1.9,0.6,1.4,at=(0,${y},0))`, fov).equals(wall);
    return [matchesWall(7), matchesWall(5.2)];
  },
});

export default test<Action, undefined, { camera: typeof camera }>({
  id: "hidden-edges",
  hosts: { camera },
  maxSteps: 1,
  choices: () => [42, 48, 52].flatMap(fov =>
    [-30, 30].map(side => choice<Action>({ fov, side }))),
  act(w, a) { w.hosts.camera.send(a); },
  reply(_w, _event, matches) {
    expect(matches, "hide-rear-edges-keep-flush").toEqual([true, false]);
  },
});
