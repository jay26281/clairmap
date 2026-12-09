// 阅读视图里鼠标停在内容上时显示的位置说明（PRV-001）。来自资料的部分（单元格地址）先转义再放进提示框。

import type { Locator } from "./commands";
import { t } from "./i18n";
import { escapedText, locatorPieces } from "./reading";
import { currentRules } from "./state.svelte";

export function locatorTitle(locator: Locator): string {
  return locatorPieces(locator)
    .map((piece) => {
      switch (piece.kind) {
        case "page":
          return t("doc.loc.page", { number: piece.number });
        case "slide":
          return t("doc.loc.slide", { number: piece.number });
        case "line":
          return t("doc.loc.line", { number: piece.number });
        case "lines":
          return t("doc.loc.lines", { start: piece.start, end: piece.end });
        case "record":
          return t("doc.loc.record", { number: piece.number });
        case "cell":
          return t("doc.loc.cell", { cell: escapedText(piece.text, currentRules().names) });
      }
      return "";
    })
    .filter((text) => text !== "")
    .join(" · ");
}
