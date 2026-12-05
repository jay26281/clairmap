"""各行业生成脚本共用的、与业务内容无关的工具函数。

- corpus.Corpus：包装 fmtkit.manifest.Manifest（路径、种子、Windows 路径合法性、check=True、收尾）
- quota.check：按 testdata/generators/README.md 第 2、3 节检查数量与篇幅下限（validate 不查的部分）

这里不放任何行业内容（单位、人员、系统、正文、场景），各行业在自己的脚本里写。
"""
