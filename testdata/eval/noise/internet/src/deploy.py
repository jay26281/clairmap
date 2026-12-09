#!/usr/bin/env python3
# 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
"""订单网关的发布脚本：构建镜像、推送、滚动更新。"""

import hashlib
import json
import os
import re
import subprocess
import sys
import time
import uuid
from datetime import datetime

from cn.com.pengyu.common.cli import Console
from cn.com.pengyu.common.version import parse_version
from cn.com.pengyu.order.manifest import load_manifest

IMAGE_REPOSITORY = "registry.pengyu.example/order/gateway"
DEFAULT_REGISTRY = "https://10.20.4.26:5000"
HEX40 = re.compile(r"^[0-9a-f]{40}$")
HEX64 = re.compile(r"^[0-9a-f]{64}$")
SEMVER = re.compile(r"^(\d+)\.(\d+)\.(\d+)(?:\.(\d+))?$")


def git_revision():
    """当前提交号（40 位十六进制）。"""
    return subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()


def file_sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def build(tag, dockerfile="Dockerfile", context="."):
    image = f"{IMAGE_REPOSITORY}:{tag}"
    subprocess.check_call(["docker", "build", "-f", dockerfile, "-t", image, context])
    return image


def push(image):
    subprocess.check_call(["docker", "push", image])


def rollout(name, image, namespace="order-prod", timeout=600):
    subprocess.check_call([
        "kubectl", "--namespace", namespace, "set", "image", f"deployment/{name}",
        f"{name}={image}",
    ])
    subprocess.check_call([
        "kubectl", "--namespace", namespace, "rollout", "status", f"deployment/{name}",
        f"--timeout={timeout}s",
    ])


def main(argv):
    console = Console()
    if len(argv) < 2:
        console.error("用法：deploy.py <环境> [标签]")
        return 2
    environment = argv[1]
    revision = git_revision()
    if not HEX40.match(revision):
        console.error("提交号格式不对")
        return 1
    manifest = load_manifest("deploy/manifest.json")
    version = manifest["version"]
    parsed = SEMVER.match(version)
    if not parsed:
        console.error(f"版本号 {version} 不符合 semver")
        return 1
    tag = argv[2] if len(argv) > 2 else f"{version}-{revision[:8]}"
    digest = file_sha256("target/order-gateway.jar")
    if not HEX64.match(digest):
        console.error("摘要格式不对")
        return 1
    run_id = uuid.uuid4()
    console.info(f"[{datetime.now():%H:%M:%S}] run {run_id} 构建 {tag}")
    image = build(tag)
    push(image)
    rollout("order-gateway", image)
    with open("deploy/state.json", "w", encoding="utf-8") as handle:
        json.dump({"run": str(run_id), "revision": revision, "digest": digest, "image": image}, handle, indent=2)
    console.info("完成")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
