#!/usr/bin/env python3
"""Otoha OLP v1.0（.olp）确定性封装与校验工具。

复用 `otoha-runtime pack-olp`（原生 Rust `OlexV2Builder`）编译 OLEX v2 词库并生成合规
`manifest.json` + `COMPLETE`，随后写入 LICENSE/NOTICE/README.md，确定性封装为
`tar + zstd -19` `.olp` 归档与 `.olp.sha256`，最后通过 `otoha-runtime check-olp`
完成解包与全量 SHA-256 校验。

许可证：GPL-3.0-or-later
"""

from __future__ import annotations

import argparse
import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

DETERMINISTIC_MTIME = 1_765_000_000  # 固定时间戳保证可复现构建
ID_RE = re.compile(r"^[a-z0-9][a-z0-9._-]{1,63}$")
SHA_RE = re.compile(r"^[0-9a-f]{64}$")
ALLOWED_CAPABILITIES = {
    "olex_v1",
    "olex_v2",
    "abbr_index",
    "phrase_block_index",
    "long_phrases",
    "entry_tags",
    "tombstones",
    "extra_legal",
    "s2t_map",
    "emoji_map",
}


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(1024 * 1024)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def validate_manifest_against_schema(manifest: dict, schema_path: Path) -> None:
    """内置结构校验 + 可选 jsonschema 完整校验（不依赖 assert，避免 python -O 跳过校验）。"""
    if manifest.get("spec_version") != "olp/1.0":
        raise ValueError("spec_version 必须为 olp/1.0")
    lex_id = manifest.get("lexicon_id", "")
    if not (isinstance(lex_id, str) and ID_RE.match(lex_id)):
        raise ValueError(f"非法 lexicon_id: {lex_id}")
    if manifest.get("role") not in ("base", "domain", "patch", "mapping"):
        raise ValueError("非法 role")
    caps = manifest.get("required_capabilities", [])
    if not (isinstance(caps, list) and len(caps) >= 1):
        raise ValueError("required_capabilities 不能为空")
    unknown = set(caps) - ALLOWED_CAPABILITIES
    if unknown:
        raise ValueError(f"未知能力声明: {unknown}")
    compat = manifest.get("compatibility", {})
    if not isinstance(compat, dict) or compat.get("syllable_normalization") != "otoha_pinyin_v1":
        raise ValueError("compatibility.syllable_normalization 必须为 otoha_pinyin_v1")
    storage = manifest.get("storage", {})
    if not isinstance(storage, dict) or storage.get("olex_version") not in (1, 2):
        raise ValueError("storage.olex_version 必须为 1 或 2")
    if not SHA_RE.match(str(storage.get("sha256", ""))):
        raise ValueError("storage.sha256 格式非法")
    ws = manifest.get("weight_scale", {})
    if not isinstance(ws, dict) or ws.get("norm_mode") not in ("log_prob", "relative_boost"):
        raise ValueError("weight_scale.norm_mode 非法")
    if not (isinstance(ws.get("max_boost"), (int, float)) and ws["max_boost"] >= 0):
        raise ValueError("weight_scale.max_boost 必须为非负数")

    try:
        import jsonschema  # type: ignore

        schema = json.loads(schema_path.read_text(encoding="utf-8"))
        jsonschema.validate(instance=manifest, schema=schema)
    except ImportError:
        pass


def pack_deterministic_zstd_tar(src_dir: Path, out_olp: Path, zstd_level: int = 19) -> None:
    """按严格字典序、固定 uid/gid/mtime 打包 POSIX ustar tar 并以单帧 zstd 压缩。"""
    zstd_bin = shutil.which("zstd")
    if not zstd_bin:
        raise RuntimeError("未找到 `zstd` 可执行文件，请先安装 zstd")

    files = sorted(
        (p for p in src_dir.rglob("*") if p.is_file()),
        key=lambda p: p.relative_to(src_dir).as_posix(),
    )
    out_olp.parent.mkdir(parents=True, exist_ok=True)
    tmp_tar = out_olp.with_suffix(".olp.tmp.tar")
    tmp_olp = out_olp.with_suffix(".olp.tmp")
    try:
        with tarfile.open(tmp_tar, "w", format=tarfile.USTAR_FORMAT) as tf:
            for fpath in files:
                rel = fpath.relative_to(src_dir).as_posix()
                data = fpath.read_bytes()
                ti = tarfile.TarInfo(name=rel)
                ti.size = len(data)
                ti.mode = 0o444 if rel.endswith(".olex") else 0o644
                ti.uid = 0
                ti.gid = 0
                ti.uname = ""
                ti.gname = ""
                ti.mtime = DETERMINISTIC_MTIME
                tf.addfile(ti, io.BytesIO(data))
        subprocess.run(
            [zstd_bin, f"-{zstd_level}", "-T0", "--force", "-q", str(tmp_tar), "-o", str(tmp_olp)],
            check=True,
        )
        tmp_olp.replace(out_olp)
    finally:
        tmp_tar.unlink(missing_ok=True)
        tmp_olp.unlink(missing_ok=True)


def main() -> int:
    parser = argparse.ArgumentParser(description="Otoha OLP v1.0 离线编译与确定性打包工具")
    parser.add_argument("--input-jsonl", type=Path, required=True, help="标准化词条 JSONL 输入")
    parser.add_argument("--manifest-template", type=Path, required=True, help="OLP manifest.json 模板")
    parser.add_argument("--output-dir", type=Path, required=True, help=".olp 输出目录")
    parser.add_argument("--runtime-bin", type=Path, required=True, help="otoha-runtime 可执行文件路径")
    parser.add_argument("--license-file", type=Path, required=True, help="写入包内 LICENSE 的许可证全文")
    parser.add_argument("--notice-file", type=Path, default=None, help="可选写入包内 NOTICE")
    parser.add_argument("--readme-file", type=Path, default=None, help="可选写入包内 README.md")
    parser.add_argument("--zstd-level", type=int, default=19, help="zstd 压缩等级（默认 19）")
    parser.add_argument("--query", action="append", default=[], help="打包后用 check-olp 验证的样例拼音")
    parser.add_argument("--keep-unpacked", type=Path, default=None, help="可选保留未压缩目录副本")
    args = parser.parse_args()

    repo_root = Path(__file__).resolve().parent.parent
    schema_path = repo_root / "schema" / "otoha-lexicon-manifest-v1.schema.json"

    with tempfile.TemporaryDirectory(prefix="otoha-pack-olp-") as td:
        stage_dir = Path(td)
        pack_cmd = [
            str(args.runtime_bin),
            "pack-olp",
            str(args.input_jsonl),
            str(args.manifest_template),
            str(stage_dir),
        ]
        res = subprocess.run(pack_cmd, check=True, capture_output=True, text=True)
        pack_report = json.loads(res.stdout)

        manifest = json.loads((stage_dir / "manifest.json").read_text(encoding="utf-8"))
        validate_manifest_against_schema(manifest, schema_path)

        shutil.copyfile(args.license_file, stage_dir / "LICENSE")
        if args.notice_file and args.notice_file.is_file():
            shutil.copyfile(args.notice_file, stage_dir / "NOTICE")
        if args.readme_file and args.readme_file.is_file():
            shutil.copyfile(args.readme_file, stage_dir / "README.md")

        lex_id = manifest["lexicon_id"]
        out_olp = args.output_dir / f"{lex_id}.olp"
        pack_deterministic_zstd_tar(stage_dir, out_olp, zstd_level=args.zstd_level)

        if args.keep_unpacked is not None:
            if args.keep_unpacked.exists():
                shutil.rmtree(args.keep_unpacked)
            shutil.copytree(stage_dir, args.keep_unpacked)

        olp_sha = sha256_file(out_olp)
        olp_size = out_olp.stat().st_size
        out_olp.with_suffix(".olp.sha256").write_text(
            f"{olp_sha}  {out_olp.name}\n", encoding="utf-8"
        )

        check_cmd = [str(args.runtime_bin), "check-olp", str(out_olp)]
        for q in args.query:
            check_cmd.extend(["--query", q])
        chk = subprocess.run(check_cmd, check=True, capture_output=True, text=True)
        check_report = json.loads(chk.stdout)

        summary = {
            "ok": True,
            "lexicon_id": lex_id,
            "olp_path": str(out_olp),
            "olp_size_bytes": olp_size,
            "olp_sha256": olp_sha,
            "olex_size_bytes": pack_report["olex_size_bytes"],
            "olex_sha256": pack_report["olex_sha256"],
            "counts": pack_report["counts"],
            "cold_open_ms": check_report["cold_open_ms"],
            "full_verify_ms": check_report["full_verify_ms"],
            "queries": check_report["queries"],
        }
        print(json.dumps(summary, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
