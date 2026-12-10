// 图谱布局的 Worker（D135）：随包的文件，来源是 'self'，现行内容安全策略不用改（没有 blob: 与 eval）。
import { layout, type LayoutEdge, type LayoutNode } from "./force";

interface Request {
  id: number;
  nodes: LayoutNode[];
  edges: LayoutEdge[];
}

self.onmessage = (event: MessageEvent<Request>) => {
  const { id, nodes, edges } = event.data;
  const positions = layout(nodes, edges);
  (self as unknown as { postMessage(message: unknown): void }).postMessage({ id, positions });
};
