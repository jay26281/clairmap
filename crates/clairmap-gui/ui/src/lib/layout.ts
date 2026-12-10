// 在 Worker 里跑图谱布局（D135）：Vite 把 layout.worker.ts 打成随包的独立文件，按 'self' 加载。
import type { LayoutEdge, LayoutNode, Positions } from "./force";

let worker: Worker | null = null;
let seq = 0;
const waiting = new Map<number, (positions: Positions) => void>();

function ensure(): Worker {
  if (!worker) {
    worker = new Worker(new URL("./layout.worker.ts", import.meta.url), { type: "module" });
    worker.onmessage = (event: MessageEvent<{ id: number; positions: Positions }>) => {
      waiting.get(event.data.id)?.(event.data.positions);
      waiting.delete(event.data.id);
    };
  }
  return worker;
}

export function runLayout(nodes: LayoutNode[], edges: LayoutEdge[]): Promise<Positions> {
  seq += 1;
  const id = seq;
  return new Promise((resolve) => {
    waiting.set(id, resolve);
    ensure().postMessage({ id, nodes, edges });
  });
}
