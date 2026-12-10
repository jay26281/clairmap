// 核心一次性提示的呈现（gui.md 7.4）：核心给的是面向命令行的文字，有的带“运行 clairmap …”的写法。
// 界面认得的几类换成中文说明加按钮，并给一个归类键：同类的提示只留最新一条，过一会儿自己消失。
// 认不出的照原文显示、不自动消失（如主密钥位置与备份建议，必须让人看到）。
// 核心以后会给与入口无关的提示代码，那时改为按代码对照，这里的前缀匹配随之去掉。

/** 提示条上可以做的事：去一个页面，或接着整理图谱（extract run）。 */
export type NoticeAction = "extract";

export interface PresentedNotice {
  /** 归类键：同键的提示只保留最新一条。 */
  key?: string;
  text: string;
  sticky: boolean;
  action?: NoticeAction;
}

const GRAPH_PREFIX = "图谱投影";

/** 把核心的一条提示换成界面的写法。 */
export function presentNotice(text: string): PresentedNotice {
  if (text.startsWith(GRAPH_PREFIX)) {
    // “图谱投影：本次发布 N，失败 M，待处理 K。图谱未完整；运行 clairmap extract run 继续处理……”
    // 或“图谱投影没有完成；已提交的提及保留。稍后运行 clairmap extract run 重试……”：留下第一句，命令行的部分换成按钮。
    const cli = text.search(/(稍后)?运行 clairmap /);
    const head = (cli === -1 ? text : text.slice(0, cli)).replace(/[；，]\s*$/, "。").trim();
    return { key: "graph-projection", text: head, sticky: false, action: cli !== -1 ? "extract" : undefined };
  }
  return { text, sticky: true };
}
