// 界面图标：24×24 的线性图标，只用几何路径，随包内置、不从网络加载（第 8.7 节）。
// 这是 G1 的临时图形；D128 选定的 Tabler Icons 要经 npm 锁文件的许可证检查加入，之后按名字换成它的路径，调用处不变。

export const ICONS = {
  overview: ["M4 4h7v7H4z", "M13 4h7v4h-7z", "M13 10h7v10h-7z", "M4 13h7v7H4z"],
  docs: ["M6 3h8l4 4v14H6z", "M14 3v4h4", "M9 12h6", "M9 16h6"],
  pending: ["M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18", "M12 7v5l3 3"],
  audit: ["M5 4h14v16H5z", "M8 8h8", "M8 12h8", "M8 16h5"],
  projects: ["M3 7h7l2 2h9v10H3z"],
  settings: ["M12 9a3 3 0 1 0 0 6a3 3 0 1 0 0-6", "M12 2v3", "M12 19v3", "M2 12h3", "M19 12h3", "M5 5l2 2", "M17 17l2 2", "M5 19l2-2", "M17 7l2-2"],
  import: ["M12 3v12", "M7 10l5 5l5-5", "M4 19h16"],
  note: ["M5 4h14v12l-4 4H5z", "M15 16v4", "M15 16h4", "M8 9h8", "M8 12h5"],
  parse: ["M4 12a8 8 0 0 1 14-5", "M18 3v4h-4", "M20 12a8 8 0 0 1-14 5", "M6 21v-4h4"],
  entities: ["M6 5a2 2 0 1 0 0 4a2 2 0 1 0 0-4", "M18 5a2 2 0 1 0 0 4a2 2 0 1 0 0-4", "M12 15a2 2 0 1 0 0 4a2 2 0 1 0 0-4", "M8 7h8", "M7 9l4 6", "M17 9l-4 6"],
  search: ["M10 4a6 6 0 1 0 0 12a6 6 0 1 0 0-12", "M15 15l5 5"],
  activity: ["M3 12h4l3-7l4 14l3-7h4"],
  status: ["M12 3l9 16H3z", "M12 10v4", "M12 17v1"],
  inspector: ["M4 4h16v16H4z", "M15 4v16"],
  sidebar: ["M4 4h16v16H4z", "M9 4v16"],
  batch: ["M4 6h16", "M4 12h16", "M4 18h16"],
  back: ["M15 5l-7 7l7 7"],
  forward: ["M9 5l7 7l-7 7"],
  close: ["M6 6l12 12", "M18 6L6 18"],
  key: ["M8 11a4 4 0 1 0 0 8a4 4 0 1 0 0-8", "M11 13l9-9", "M17 7l2 2"],
  check: ["M5 12l5 5l9-10"],
} as const;

export type IconName = keyof typeof ICONS;
