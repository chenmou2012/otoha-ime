#!/usr/bin/env python3
"""部署独立零雾凇 Rime 方案（otoha.schema.yaml）。

许可证：GPL-3.0-or-later
不再读取或派生任何 rime-ice 方案文件；既可在完全空白的 Rime 目录中独立运行，
也会保留用户原有的其它 Rime 方案配置互不干扰。
"""

from __future__ import annotations

import argparse
import shutil
from pathlib import Path
import yaml


def main() -> None:
    ap = argparse.ArgumentParser(description="部署 Otoha 独立 Rime 方案（零 rime-ice 依赖）")
    ap.add_argument("--source", type=Path, default=None, help="兼容旧参数（独立方案模式不再依赖宿主机词库）")
    ap.add_argument("--output", type=Path, required=True, help="目标 Rime 用户数据目录")
    ap.add_argument("--isolated", action="store_true", help="隔离测试模式：写入最小 default.yaml")
    ap.add_argument("--register", action="store_true", help="注册 otoha 到 default.custom.yaml")
    args = ap.parse_args()

    schema_src = Path(__file__).resolve().parent / "otoha.schema.yaml"
    if not schema_src.is_file():
        raise SystemExit(f"缺少方案模板：{schema_src}")

    args.output.mkdir(parents=True, exist_ok=True, mode=0o700)
    build = args.output / "build"
    build.mkdir(exist_ok=True)

    schema_text = schema_src.read_text(encoding="utf-8")
    for dst in (args.output / "otoha.schema.yaml", build / "otoha.schema.yaml"):
        tmp = dst.with_suffix(".yaml.otoha-new")
        tmp.write_text(schema_text, encoding="utf-8")
        tmp.chmod(0o600)
        tmp.replace(dst)

    if args.isolated:
        minimal_default = {
            "config_version": "0.3.0",
            "schema_list": [{"schema": "otoha"}],
            "switcher": {
                "caption": "〔方案选单〕",
                "hotkeys": ["Control+grave"],
            },
            "menu": {"page_size": 7},
            "ascii_composer": {
                "good_old_caps_lock": True,
                "switch_key": {
                    "Shift_L": "commit_code",
                    "Shift_R": "commit_code",
                    "Control_L": "noop",
                    "Control_R": "noop",
                },
            },
        }
        dtext = yaml.safe_dump(minimal_default, allow_unicode=True, sort_keys=False)
        for dst in (args.output / "default.yaml", build / "default.yaml"):
            dst.write_text(dtext, encoding="utf-8")
            dst.chmod(0o600)

    if args.register:
        custom = args.output / "default.custom.yaml"
        cfg = yaml.safe_load(custom.read_text(encoding="utf-8")) if custom.exists() else {}
        cfg = cfg or {}
        patch = cfg.setdefault("patch", {})
        current = patch.get("schema_list")
        if current is None:
            base_default = build / "default.yaml"
            if base_default.is_file():
                current = yaml.safe_load(base_default.read_text(encoding="utf-8")).get("schema_list", [])
            else:
                current = []
        if not isinstance(current, list):
            raise SystemExit("不支持的 schema_list 补丁格式，已拒绝覆盖")
        # 保留用户既有方案，仅将独立 otoha 方案置入清单（移除历史已退役的雾凇派生项避免重复）
        legacy_ids = {"otoha_rime_ice", "otoha_double_pinyin_flypy"}
        cleaned = [
            item
            for item in current
            if not (isinstance(item, dict) and item.get("schema") in legacy_ids)
        ]
        if not any(isinstance(item, dict) and item.get("schema") == "otoha" for item in cleaned):
            cleaned.insert(0, {"schema": "otoha"})
        patch["schema_list"] = cleaned
        if custom.exists():
            backup = custom.with_name("default.custom.yaml.pre-otoha")
            if not backup.exists():
                shutil.copy2(custom, backup)
        temporary = custom.with_suffix(".yaml.otoha-new")
        temporary.write_text(yaml.safe_dump(cfg, allow_unicode=True, sort_keys=False), encoding="utf-8")
        temporary.chmod(0o600)
        temporary.replace(custom)

    print("已部署独立零雾凇 Rime 方案：otoha.schema.yaml")


if __name__ == "__main__":
    main()
