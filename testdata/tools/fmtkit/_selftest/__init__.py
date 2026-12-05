"""每个格式模块的自测用例。

约定：本目录下每个 <name>.py 提供
    def run(mb: fmtkit.manifest.ManifestBuilder, rng: random.Random) -> None
用 mb.add(...) 写出该模块支持的每种格式的一个样本并登记 manifest 条目。
fmtkit.selftest 依次调用它们，然后写 manifest 并运行 validate。
"""
