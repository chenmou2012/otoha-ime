#!/usr/bin/env python3
"""将 Otoha 神经模型目录与必需的 OLEX v1 基础词库封装为自包含 OMP 模型包（`.omp`，`tar + zstd`）。

许可证：GPL-3.0-or-later
原生支持 OMP v2.0（默认推荐）并保留历史 OMP v1.0 兼容封装路径：
1. OMP v2.0 目录（`spec_version == "2.0"` 或存在 `weights.safetensors`）：
   单文件 SafeTensors 神经权重 + 必需 `lexicon.olex` + 可选 `lexicon_rules.json` / `sae_patch.safetensors`；
2. 历史 OMP v1.0 / ONNX v2 目录（存在 `encoder.onnx`、`decoder.onnx`、`lm_head.bin`）：
   仅用于历史归档复现。
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import io
import json
import math
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
from typing import Any

OMP_V1_SPEC_VERSION = "1.0"
OMP_V2_SPEC_VERSION = "2.0"
DEFAULT_MIN_RUNTIME_V1 = "0.4.0"
DEFAULT_MIN_RUNTIME_V2 = "0.5.0-rc.1"
DEFAULT_MIN_ORT_API = 24
OLEX_HEADER_SIZE = 64
OLEX_DIR_ENTRY_SIZE = 24
SAFETENSORS_MAX_HEADER_BYTES = 16 * 1024 * 1024
SAE_PATCH_MAX_BYTES = 16 * 1024 * 1024
SAE_PATCH_FORMAT = "otoha_sae_patch/1.0"
SAE_PATCH_SITES = {
    "ctx_enc_last",
    "enc_ctx_inj",
    "dec_ctx_1",
    "dec_ctx_3",
    "dec_ffn_last",
    "dec_engram",
}
SAE_PATCH_TENSOR_SUFFIXES = ("w_enc", "eff_bias", "threshold", "w_dec", "scale", "shift")
SAFETENSORS_DTYPE_BYTES = {
    "F32": 4,
    "F16": 2,
    "BF16": 2,
    "I8": 1,
    "U8": 1,
    "I16": 2,
    "U16": 2,
    "I32": 4,
    "U32": 4,
    "I64": 8,
    "U64": 8,
    "F64": 8,
    "BOOL": 1,
}

SEMVER_RE = re.compile(r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z.-]+)?$")
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
MODEL_ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$")
ALLOWED_CAPABILITIES_V1 = {
    "onnx_v2",
    "lm_head_f32",
    "decoder_engram_hanzi",
    "decoder_engram_dual_modal",
    "encoder_engram",
    "context_v2",
    "olex_v1",
    "lexicon_rules_v1",
}
ALLOWED_CAPABILITIES_V2 = {
    "omp_v2_safetensors",
    "decoder_engram_hanzi",
    "decoder_engram_dual_modal",
    "encoder_engram",
    "context_v2",
    "gqa",
    "rmsnorm",
    "olex_v1",
    "lexicon_rules_v1",
}


def sha256_file(path: Path) -> tuple[str, int]:
    """流式计算文件的 SHA-256 摘要与字节体积。"""
    h = hashlib.sha256()
    total = 0
    with path.open("rb") as f:
        while True:
            chunk = f.read(65536)
            if not chunk:
                break
            h.update(chunk)
            total += len(chunk)
    return h.hexdigest(), total


def inspect_safetensors(path: Path) -> dict[str, Any]:
    """零依赖校验 SafeTensors 头部帧、偏移区间与张量字节数，并返回元数据与张量目录。"""
    file_size = path.stat().st_size
    if file_size < 8:
        raise ValueError(f"SafeTensors 文件长度不足：{path}")
    with path.open("rb") as f:
        header_len = struct.unpack("<Q", f.read(8))[0]
        if header_len == 0 or header_len > SAFETENSORS_MAX_HEADER_BYTES:
            raise ValueError(f"SafeTensors 头部长度非法（{header_len} 字节）：{path}")
        if 8 + header_len > file_size:
            raise ValueError(f"SafeTensors 头部超出文件体积：{path}")
        header_bytes = f.read(header_len)

    try:
        header = json.loads(header_bytes.decode("utf-8"))
    except Exception as exc:
        raise ValueError(f"SafeTensors 头部 JSON 解析失败（{path}）：{exc}") from exc
    if not isinstance(header, dict):
        raise ValueError(f"SafeTensors 头部必须为 JSON 对象：{path}")

    data_len = file_size - 8 - header_len
    metadata: dict[str, str] = {}
    tensors: dict[str, dict[str, Any]] = {}
    for name, entry in header.items():
        if name == "__metadata__":
            if isinstance(entry, dict):
                metadata = {str(k): str(v) for k, v in entry.items()}
            continue
        if not isinstance(entry, dict):
            raise ValueError(f"SafeTensors 张量项格式非法：{name}")
        dtype = str(entry.get("dtype", ""))
        if dtype not in SAFETENSORS_DTYPE_BYTES:
            raise ValueError(f"SafeTensors 张量 {name} 包含不支持的 dtype：{dtype}")
        shape = entry.get("shape")
        offsets = entry.get("data_offsets")
        if not isinstance(shape, list) or not all(isinstance(x, int) and x >= 0 for x in shape):
            raise ValueError(f"SafeTensors 张量 {name} 的 shape 非法：{shape}")
        if (
            not isinstance(offsets, list)
            or len(offsets) != 2
            or not all(isinstance(x, int) for x in offsets)
        ):
            raise ValueError(f"SafeTensors 张量 {name} 的 data_offsets 非法：{offsets}")
        begin, end = offsets
        if begin < 0 or end < begin or end > data_len:
            raise ValueError(f"SafeTensors 张量 {name} 偏移越界：[{begin}, {end}) / {data_len}")
        elem_count = math.prod(shape) if shape else 1
        expected_bytes = elem_count * SAFETENSORS_DTYPE_BYTES[dtype]
        if end - begin != expected_bytes:
            raise ValueError(
                f"SafeTensors 张量 {name} 字节长度与形状不符：区间 {end - begin}，预期 {expected_bytes}"
            )
        tensors[name] = {"dtype": dtype, "shape": shape, "data_offsets": offsets}

    return {
        "size_bytes": file_size,
        "header_len": header_len,
        "metadata": metadata,
        "tensors": tensors,
    }


def validate_sae_patch(path: Path, expected_checkpoint_sha256: str) -> dict[str, Any]:
    """校验可选稀疏 JumpReLU 特征补丁 sae_patch.safetensors 的元数据与张量契约。"""
    info = inspect_safetensors(path)
    if info["size_bytes"] > SAE_PATCH_MAX_BYTES:
        raise ValueError(
            f"sae_patch.safetensors 体积超过上限（{info['size_bytes']} > {SAE_PATCH_MAX_BYTES}）"
        )
    meta = info["metadata"]
    fmt = meta.get("format", "")
    if fmt != SAE_PATCH_FORMAT:
        raise ValueError(f"sae_patch.safetensors 的 __metadata__.format 必须为 {SAE_PATCH_FORMAT}，实际：{fmt!r}")
    patch_ckpt = meta.get("checkpoint_sha256", "").lower()
    if patch_ckpt != expected_checkpoint_sha256.lower():
        raise ValueError(
            f"sae_patch.safetensors 绑定的 checkpoint_sha256（{patch_ckpt}）"
            f"与模型清单（{expected_checkpoint_sha256}）不匹配"
        )

    by_site: dict[str, dict[str, dict[str, Any]]] = {}
    for tname, tinfo in info["tensors"].items():
        if "." not in tname:
            raise ValueError(f"sae_patch.safetensors 含非法张量名：{tname}")
        site, suffix = tname.rsplit(".", 1)
        if site not in SAE_PATCH_SITES:
            raise ValueError(f"sae_patch.safetensors 含未知因果位点：{site}")
        if suffix not in SAE_PATCH_TENSOR_SUFFIXES:
            raise ValueError(f"sae_patch.safetensors 含未知张量后缀：{tname}")
        if tinfo["dtype"] != "F32":
            raise ValueError(f"sae_patch.safetensors 张量 {tname} 必须为 F32，实际：{tinfo['dtype']}")
        by_site.setdefault(site, {})[suffix] = tinfo

    if not by_site:
        raise ValueError("sae_patch.safetensors 未包含任何启用的位点张量")

    site_ranks: dict[str, int] = {}
    for site, parts in by_site.items():
        missing = [s for s in SAE_PATCH_TENSOR_SUFFIXES if s not in parts]
        if missing:
            raise ValueError(f"sae_patch.safetensors 位点 {site} 缺少必需张量：{missing}")
        w_enc_shape = parts["w_enc"]["shape"]
        w_dec_shape = parts["w_dec"]["shape"]
        if len(w_enc_shape) != 2 or w_enc_shape != w_dec_shape:
            raise ValueError(f"sae_patch.safetensors 位点 {site} 的 w_enc/w_dec 形状非法")
        r, _d = w_enc_shape
        if not (1 <= r <= 32):
            raise ValueError(f"sae_patch.safetensors 位点 {site} 特征数 r={r} 越界（要求 1..=32）")
        for vec_name in ("eff_bias", "threshold", "scale", "shift"):
            if parts[vec_name]["shape"] != [r]:
                raise ValueError(
                    f"sae_patch.safetensors 位点 {site}.{vec_name} 形状应为 [{r}]，实际 {parts[vec_name]['shape']}"
                )
        site_ranks[site] = r

    return {
        "size_bytes": info["size_bytes"],
        "patch_name": meta.get("patch_name", ""),
        "sites": site_ranks,
    }


def inspect_olex(path: Path) -> dict[str, Any]:
    """校验 OLEX v1 二进制词库头部、内置摘要与数据段，并提取音节集合。"""
    raw = path.read_bytes()
    if len(raw) < OLEX_HEADER_SIZE:
        raise ValueError(f"词库文件长度不足：{path}")
    magic, version, _flags, syllable_count, section_count = struct.unpack_from("<4sIIII", raw, 0)
    if magic != b"OLEX":
        raise ValueError(f"词库魔数非法（预期 OLEX）：{path}")
    if version != 1:
        raise ValueError(f"不支持的 OLEX 词库版本：{version}")
    expected_body_sha = raw[32:64]
    actual_body_sha = hashlib.sha256(raw[OLEX_HEADER_SIZE:]).digest()
    if actual_body_sha != expected_body_sha:
        raise ValueError(f"词库内置载荷 SHA-256 校验失败：{path}")

    if OLEX_HEADER_SIZE + section_count * OLEX_DIR_ENTRY_SIZE > len(raw):
        raise ValueError(f"词库段目录表越界：{path}")

    sections: dict[int, tuple[int, int, int]] = {}
    for i in range(section_count):
        base = OLEX_HEADER_SIZE + i * OLEX_DIR_ENTRY_SIZE
        kind, offset, byte_len, item_count = struct.unpack_from("<IQQI", raw, base)
        if offset + byte_len > len(raw):
            raise ValueError(f"词库段 {kind} 偏移越界：{path}")
        sections[kind] = (offset, byte_len, item_count)

    for req_sec in (1, 2, 3, 4, 7):
        if req_sec not in sections:
            raise ValueError(f"词库缺少必需数据段 {req_sec}：{path}")

    pool_off, pool_len, _ = sections[7]
    pool = raw[pool_off : pool_off + pool_len]
    syl_off, syl_len, _ = sections[1]
    required_syl_bytes = (syllable_count + 1) * 8
    if required_syl_bytes > syl_len or syl_off + required_syl_bytes > len(raw):
        raise ValueError(f"词库音节表长度不足或越界：{path}")
    lex_syllables: set[str] = set()
    for sid in range(1, syllable_count + 1):
        s_off, s_len = struct.unpack_from("<II", raw, syl_off + sid * 8)
        if s_off + s_len > pool_len:
            raise ValueError(f"词库音节 {sid} 字符串偏移越界：{path}")
        lex_syllables.add(pool[s_off : s_off + s_len].decode("utf-8"))

    return {
        "olex_version": version,
        "size_bytes": len(raw),
        "sha256": hashlib.sha256(raw).hexdigest(),
        "sections": sorted(sections.keys()),
        "syllable_count": syllable_count,
        "single_chars": sections[3][2],
        "phrases_2_4": sections[4][2],
        "s2t_entries": sections[5][2] if 5 in sections else 0,
        "emoji_entries": sections[6][2] if 6 in sections else 0,
        "syllables": lex_syllables,
    }


def check_syllable_coverage(syllables: list[str], olex_info: dict[str, Any]) -> None:
    """检查模型 ASCII 音节在内置 OLEX 词库中的覆盖率。"""
    model_ascii_syls = [s for s in syllables if s.isascii() and s.isalpha() and s.islower()]
    missing_in_lex = [s for s in model_ascii_syls if s not in olex_info["syllables"]]
    matched = len(model_ascii_syls) - len(missing_in_lex)
    if not model_ascii_syls or matched * 100 < len(model_ascii_syls) * 90:
        raise ValueError(
            f"内嵌词库与模型音节表严重失配（命中 {matched}/{len(model_ascii_syls)}）"
        )
    if missing_in_lex:
        print(
            f"提示：模型中有 {len(missing_in_lex)} 个罕见 ASCII 音节不在词库中：{missing_in_lex}",
            file=sys.stderr,
        )


def infer_v2_architecture(arch: dict[str, Any], context_spec: dict[str, Any] | None) -> str:
    """从 OMP v2.0 显式 arch 块推导人类可读架构简称。"""
    enc = arch.get("encoder", {})
    dec = arch.get("decoder", {})
    enc_l = int(enc.get("layers", 0))
    dec_l = int(dec.get("layers", 0))
    hidden = int(arch.get("hidden", 0))
    parts = [f"{enc_l}E{dec_l}D", f"d{hidden}"]
    if context_spec is not None:
        parts.append(f"ctx{int(context_spec.get('max_ctx_len', 64))}")
    return "-".join(parts)


def derive_v2_capabilities(
    *,
    arch: dict[str, Any],
    engram: dict[str, Any] | None,
    encoder_engram: dict[str, Any] | None,
    context_spec: dict[str, Any] | None,
    has_rules: bool,
    existing_caps: list[str] | None = None,
) -> list[str]:
    """根据 OMP v2.0 架构与组件清单推导必需能力列表（始终含 omp_v2_safetensors 与 olex_v1）。"""
    caps: list[str] = ["omp_v2_safetensors", "olex_v1"]
    enc = arch.get("encoder", {})
    dec = arch.get("decoder", {})

    dec_engram_layer = int(dec.get("engram_layer", -1))
    if dec_engram_layer >= 0 or engram is not None:
        mode = (engram or {}).get("mode") or dec.get("engram_mode") or "dual_modal"
        caps.append("decoder_engram_dual_modal" if mode == "dual_modal" else "decoder_engram_hanzi")

    enc_engram_layer = int(enc.get("engram_layer", -1))
    if enc_engram_layer >= 0 or encoder_engram is not None:
        caps.append("encoder_engram")

    if context_spec is not None:
        caps.append("context_v2")

    enc_heads = int(enc.get("heads", 0))
    enc_kv = int(enc.get("kv_heads", enc_heads))
    dec_heads = int(dec.get("heads", 0))
    dec_kv = int(dec.get("kv_heads", dec_heads))
    ctx_heads = int((context_spec or {}).get("ctx_heads", 0))
    ctx_kv = int((context_spec or {}).get("ctx_kv_heads", ctx_heads)) if context_spec else 0
    if (enc_kv and enc_kv < enc_heads) or (dec_kv and dec_kv < dec_heads) or (ctx_kv and ctx_kv < ctx_heads):
        caps.append("gqa")

    if enc.get("norm") == "rmsnorm" or dec.get("norm") == "rmsnorm":
        caps.append("rmsnorm")

    if has_rules:
        caps.append("lexicon_rules_v1")

    for cap in existing_caps or []:
        if cap in ALLOWED_CAPABILITIES_V2 and cap not in caps:
            caps.append(cap)

    return caps


def validate_omp_v2_manifest(manifest: dict[str, Any], schema_path: Path | None = None) -> None:
    """执行 OMP v2.0 零依赖严格校验（含强制 lexicon 与 olex_v1）；若安装 jsonschema 则额外按 Schema 复核。"""
    required_top = [
        "spec_version",
        "min_runtime_version",
        "required_capabilities",
        "metadata",
        "checkpoint_sha256",
        "components",
        "arch",
        "tokens",
        "syllables",
        "legal",
        "lexicon",
    ]
    for key in required_top:
        if key not in manifest or manifest[key] is None:
            raise ValueError(f"OMP v2.0 清单缺少必需顶层字段或为空：{key}")

    if manifest["spec_version"] != OMP_V2_SPEC_VERSION:
        raise ValueError(f"OMP v2.0 spec_version 必须为 {OMP_V2_SPEC_VERSION}")
    if not SEMVER_RE.match(str(manifest["min_runtime_version"])):
        raise ValueError(f"min_runtime_version 非法：{manifest['min_runtime_version']}")
    max_rt = manifest.get("max_runtime_version")
    if max_rt is not None and not SEMVER_RE.match(str(max_rt)):
        raise ValueError(f"max_runtime_version 非法：{max_rt}")

    caps = manifest["required_capabilities"]
    if not isinstance(caps, list) or not caps or len(caps) != len(set(caps)):
        raise ValueError("required_capabilities 必须为非空且无重复的字符串列表")
    unknown_caps = [c for c in caps if c not in ALLOWED_CAPABILITIES_V2]
    if unknown_caps:
        raise ValueError(f"OMP v2.0 包含未知能力标识：{unknown_caps}")
    for must_cap in ("omp_v2_safetensors", "olex_v1"):
        if must_cap not in caps:
            raise ValueError(f"OMP v2.0 required_capabilities 必须包含 {must_cap}")

    md = manifest["metadata"]
    if not isinstance(md, dict):
        raise ValueError("metadata 必须为对象")
    if not MODEL_ID_RE.match(str(md.get("model_id", ""))):
        raise ValueError(f"metadata.model_id 非法：{md.get('model_id')}")
    if not str(md.get("display_name", "")).strip():
        raise ValueError("metadata.display_name 不能为空")
    if not str(md.get("license", "")).strip():
        raise ValueError("metadata.license 不能为空")
    if not SHA256_RE.match(str(manifest["checkpoint_sha256"])):
        raise ValueError("checkpoint_sha256 必须为 64 位小写十六进制字符串")

    comps = manifest["components"]
    if not isinstance(comps, dict):
        raise ValueError("components 必须为对象")
    weights = comps.get("weights")
    if (
        not isinstance(weights, dict)
        or weights.get("format") != "safetensors"
        or not str(weights.get("path", "")).strip()
        or not SHA256_RE.match(str(weights.get("sha256", "")))
        or int(weights.get("size_bytes", 0)) < 16
    ):
        raise ValueError("components.weights 不符合 OMP v2.0 SafeTensors 规范")
    for forbidden in ("encoder", "decoder", "context_encoder"):
        if forbidden in comps:
            raise ValueError(f"OMP v2.0 components 严禁包含历史 ONNX 字段：{forbidden}")

    arch = manifest["arch"]
    if not isinstance(arch, dict) or arch.get("family") != "otoha_seq2seq_v2":
        raise ValueError("arch.family 必须为 otoha_seq2seq_v2")
    if len(manifest["tokens"]) != int(arch["vocab_size"]):
        raise ValueError("arch.vocab_size 与 tokens 列表长度不一致")
    if len(manifest["syllables"]) != int(arch["syllable_vocab_size"]):
        raise ValueError("arch.syllable_vocab_size 与 syllables 列表长度不一致")

    has_ctx_cap = "context_v2" in caps
    ctx_spec = manifest.get("context")
    if has_ctx_cap != (ctx_spec is not None):
        raise ValueError("required_capabilities 中的 context_v2 与顶层 context 配置必须同时存在")

    lex = manifest["lexicon"]
    if (
        not isinstance(lex, dict)
        or lex.get("olex_version") != 1
        or lex.get("syllable_normalization") != "otoha_pinyin_v1"
        or not SHA256_RE.match(str(lex.get("sha256", "")))
        or int(lex.get("size_bytes", 0)) < OLEX_HEADER_SIZE
        or not str(lex.get("license", "")).strip()
    ):
        raise ValueError("lexicon 字段不符合 OMP v2.0 强制 OLEX v1 规范")
    if lex.get("rules_path") is not None:
        if not SHA256_RE.match(str(lex.get("rules_sha256", ""))):
            raise ValueError("声明 lexicon.rules_path 时必须提供合法的 rules_sha256")
        if "lexicon_rules_v1" not in caps:
            raise ValueError("声明 lexicon.rules_path 时 required_capabilities 必须包含 lexicon_rules_v1")

    if schema_path is not None and schema_path.is_file():
        try:
            import jsonschema  # type: ignore

            schema = json.loads(schema_path.read_text(encoding="utf-8"))
            jsonschema.Draft202012Validator(schema).validate(manifest)
        except ModuleNotFoundError:
            pass


def build_omp_v2_manifest(
    *,
    base_manifest: dict[str, Any],
    weights_path: Path,
    lexicon_path: Path,
    rules_path: Path | None,
    model_id: str,
    display_name: str,
    version: str,
    min_runtime_version: str,
    max_runtime_version: str | None,
    neural_license: str,
    lexicon_license: str,
    lexicon_source: str,
    architecture: str | None,
    homepage: str,
    policy_overrides: dict[str, Any] | None = None,
) -> tuple[dict[str, Any], dict[str, Any], dict[str, Any]]:
    """构建完整 OMP v2.0 清单，并返回 (manifest, olex_info, weights_info)。"""
    weights_info = inspect_safetensors(weights_path)
    weights_sha, weights_size = sha256_file(weights_path)

    olex_info = inspect_olex(lexicon_path)
    syllables = list(base_manifest["syllables"])
    tokens = list(base_manifest["tokens"])
    check_syllable_coverage(syllables, olex_info)

    rules_sha = None
    rules_rel = None
    if rules_path is not None:
        rules_raw = rules_path.read_bytes()
        rules_doc = json.loads(rules_raw.decode("utf-8"))
        if int(rules_doc.get("rules_version", 0)) != 1:
            raise ValueError(f"lexicon_rules.json 的 rules_version 必须为 1：{rules_path}")
        rules_sha = hashlib.sha256(rules_raw).hexdigest()
        rules_rel = "lexicon_rules.json"

    base_lex = base_manifest.get("lexicon") if isinstance(base_manifest.get("lexicon"), dict) else {}
    default_policy: dict[str, Any] = {
        "single_syllable_classic_first": True,
        "enable_abbr_lattice": True,
        "enable_partial_tail": True,
        "max_classic_prefix_words": 4,
    }
    if isinstance(base_lex.get("policy"), dict):
        default_policy.update(base_lex["policy"])
    if policy_overrides:
        default_policy.update(policy_overrides)

    arch = dict(base_manifest["arch"])
    arch["vocab_size"] = len(tokens)
    arch["syllable_vocab_size"] = len(syllables)
    context_spec = base_manifest.get("context")
    engram = base_manifest.get("engram")
    encoder_engram = base_manifest.get("encoder_engram")

    caps = derive_v2_capabilities(
        arch=arch,
        engram=engram,
        encoder_engram=encoder_engram,
        context_spec=context_spec,
        has_rules=rules_path is not None,
        existing_caps=list(base_manifest.get("required_capabilities", [])),
    )

    combined_license = (
        neural_license
        if neural_license == lexicon_license
        else f"{neural_license} AND {lexicon_license}"
    )
    base_md = base_manifest.get("metadata") if isinstance(base_manifest.get("metadata"), dict) else {}
    arch_str = (
        architecture
        or (str(base_md.get("architecture", "")).strip() or None)
        or infer_v2_architecture(arch, context_spec)
    )

    lex_obj: dict[str, Any] = {
        "path": "lexicon.olex",
        "sha256": olex_info["sha256"],
        "size_bytes": olex_info["size_bytes"],
        "olex_version": olex_info["olex_version"],
        "required_sections": olex_info["sections"],
        "syllable_normalization": "otoha_pinyin_v1",
        "license": lexicon_license,
        "source": lexicon_source,
        "policy": default_policy,
    }
    if rules_rel is not None:
        lex_obj["rules_path"] = rules_rel
        lex_obj["rules_sha256"] = rules_sha

    manifest: dict[str, Any] = {
        "spec_version": OMP_V2_SPEC_VERSION,
        "package_kind": "model",
        "min_runtime_version": min_runtime_version,
        "required_capabilities": caps,
        "syllable_scheme": "otoha_pinyin_v1",
        "metadata": {
            "model_id": model_id,
            "display_name": display_name,
            "version": version,
            "license": combined_license,
            "architecture": arch_str,
            "created_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "homepage": homepage,
        },
        "checkpoint_sha256": str(base_manifest["checkpoint_sha256"]).lower(),
        "step": int(base_manifest.get("step", 0)),
        "components": {
            "neural_license": neural_license,
            "weights": {
                "path": "weights.safetensors",
                "sha256": weights_sha,
                "size_bytes": weights_size,
                "format": "safetensors",
            },
        },
        "arch": arch,
        "tokens": tokens,
        "syllables": syllables,
        "legal": {str(k): v for k, v in base_manifest["legal"].items()},
        "lexicon": lex_obj,
    }
    if max_runtime_version:
        manifest["max_runtime_version"] = max_runtime_version
    if base_manifest.get("recommended_decoding") is not None:
        manifest["recommended_decoding"] = base_manifest["recommended_decoding"]
    if base_manifest.get("quantization") is not None:
        manifest["quantization"] = base_manifest["quantization"]
    if engram is not None:
        manifest["engram"] = engram
    if encoder_engram is not None:
        manifest["encoder_engram"] = encoder_engram
    if context_spec is not None:
        manifest["context"] = context_spec
    if base_manifest.get("extensions") is not None:
        manifest["extensions"] = base_manifest["extensions"]

    return manifest, olex_info, weights_info


def compute_io_names_v1(
    config: dict[str, Any],
    has_encoder_engram: bool,
    context_spec: dict[str, Any] | None = None,
) -> tuple[list[str], list[str], list[str], list[str]]:
    """按历史 OMP v1.0 ONNX v2 图契约推导编码器与解码器张量名称列表。"""
    layers = int(config["decoder_layers"])
    cross_names = [f"cross_{j}_{kind}" for j in range(layers) for kind in ("k", "v")]
    past_names = [f"past_{j}_{kind}" for j in range(layers) for kind in ("k", "v")]
    present_names = [f"present_{j}_{kind}" for j in range(layers) for kind in ("k", "v")]
    enc_inputs = ["source", "encoder_hashes"] if has_encoder_engram else ["source"]
    enc_outputs = ["aligned_proj", *cross_names]
    dec_inputs = ["x", "pointer", "hashes", *cross_names, *past_names]
    dec_outputs = ["hidden", *present_names]
    if context_spec is not None:
        for layer in context_spec["enc_ctx_layers"]:
            enc_inputs.extend((f"enc_ctx_{int(layer)}_k", f"enc_ctx_{int(layer)}_v"))
        for layer in context_spec["dec_ctx_layers"]:
            dec_inputs.extend((f"dec_ctx_{int(layer)}_k", f"dec_ctx_{int(layer)}_v"))
    return enc_inputs, enc_outputs, dec_inputs, dec_outputs


def compute_context_io_names_v1(context_spec: dict[str, Any]) -> tuple[list[str], list[str]]:
    """按历史 context_v2 ONNX 契约推导前文编码器的输入输出张量名列表。"""
    ctx_layers = int(context_spec["ctx_layers"])
    ctx_inputs = ["new_ctx_base_emb", "new_ctx_ids"]
    ctx_outputs: list[str] = []
    for i in range(ctx_layers):
        for kind in ("k", "v"):
            ctx_inputs.append(f"past_ctx_{i}_{kind}")
            ctx_outputs.append(f"present_ctx_{i}_{kind}")
    for layer in context_spec["enc_ctx_layers"]:
        for kind in ("k", "v"):
            ctx_outputs.append(f"new_enc_ctx_{int(layer)}_{kind}")
    for layer in context_spec["dec_ctx_layers"]:
        for kind in ("k", "v"):
            ctx_outputs.append(f"new_dec_ctx_{int(layer)}_{kind}")
    return ctx_inputs, ctx_outputs


def infer_architecture_v1(
    config: dict[str, Any],
    engram: dict[str, Any],
    has_enc_engram: bool,
    context_spec: dict[str, Any] | None = None,
) -> str:
    """从历史 OMP v1.0 配置推断可读架构摘要。"""
    enc_l = config.get("encoder_layers", 8)
    dec_l = config.get("decoder_layers", 3)
    parts = [f"{enc_l}E{dec_l}D"]
    if config.get("gated_attention"):
        parts.append("GatedAttn")
    conv_k = int(config.get("encoder_conv_kernel", 0) or 0)
    if conv_k > 0:
        parts.append(f"Conv{conv_k}")
    if int(config.get("cross_alignment_radius", 0) or 0) > 0:
        parts.append("XAlign")
    if has_enc_engram:
        parts.append("EncEngram")
    mode = engram.get("mode") or config.get("engram_mode") or "hanzi"
    buckets = int(config.get("engram_buckets", 65536) or 65536)
    bucket_tag = f"{buckets // 1024}K" if buckets % 1024 == 0 else str(buckets)
    parts.append(f"DualEngram{bucket_tag}" if mode == "dual_modal" else f"Engram{bucket_tag}")
    if context_spec is not None:
        parts.append(f"Ctx{int(context_spec.get('max_ctx_len', 64))}")
    return "-".join(parts)


def validate_omp_v1_manifest(manifest: dict[str, Any], schema_path: Path | None = None) -> None:
    """执行历史 OMP v1.0 结构校验。"""
    required_top = [
        "spec_version",
        "min_runtime_version",
        "min_ort_api",
        "required_capabilities",
        "metadata",
        "checkpoint_sha256",
        "components",
        "lexicon",
        "config",
        "tokens",
        "syllables",
        "legal",
        "engram",
    ]
    for key in required_top:
        if key not in manifest:
            raise ValueError(f"OMP v1.0 清单缺少必需顶层字段：{key}")

    if manifest["spec_version"] != OMP_V1_SPEC_VERSION:
        raise ValueError(f"spec_version 必须为 {OMP_V1_SPEC_VERSION}")
    if not SEMVER_RE.match(str(manifest["min_runtime_version"])):
        raise ValueError(f"min_runtime_version 非法：{manifest['min_runtime_version']}")
    max_rt = manifest.get("max_runtime_version")
    if max_rt is not None and not SEMVER_RE.match(str(max_rt)):
        raise ValueError(f"max_runtime_version 非法：{max_rt}")
    if int(manifest["min_ort_api"]) < 24:
        raise ValueError(f"min_ort_api 不能小于 24：{manifest['min_ort_api']}")

    caps = manifest["required_capabilities"]
    if not isinstance(caps, list) or not caps or len(caps) != len(set(caps)):
        raise ValueError("required_capabilities 必须为非空且无重复的字符串列表")
    unknown_caps = [c for c in caps if c not in ALLOWED_CAPABILITIES_V1]
    if unknown_caps:
        raise ValueError(f"包含未知能力标识：{unknown_caps}")

    md = manifest["metadata"]
    if not MODEL_ID_RE.match(str(md.get("model_id", ""))):
        raise ValueError(f"metadata.model_id 非法：{md.get('model_id')}")
    if not str(md.get("display_name", "")).strip():
        raise ValueError("metadata.display_name 不能为空")
    if not str(md.get("license", "")).strip():
        raise ValueError("metadata.license 不能为空")
    if not SHA256_RE.match(str(manifest["checkpoint_sha256"])):
        raise ValueError("checkpoint_sha256 必须为 64 位小写十六进制字符串")

    comps = manifest["components"]
    for cname in ("encoder", "decoder"):
        spec = comps[cname]
        if spec.get("format") != "onnx" or not SHA256_RE.match(str(spec.get("sha256", ""))):
            raise ValueError(f"components.{cname} 声明不合法")
        if int(spec.get("size_bytes", 0)) <= 0:
            raise ValueError(f"components.{cname}.size_bytes 必须为正整数")

    lm = comps["lm_head"]
    cfg = manifest["config"]
    if (
        lm.get("format") != "raw_f32_le"
        or lm.get("layout") != "weights_row_major_then_bias"
        or lm.get("rows") != cfg["tokens"]
        or lm.get("cols") != cfg["hidden"]
        or lm.get("has_bias") is not True
        or not SHA256_RE.match(str(lm.get("sha256", "")))
    ):
        raise ValueError("components.lm_head 声明与 OMP v1.0 规范不符")

    lex = manifest["lexicon"]
    if (
        lex.get("olex_version") != 1
        or lex.get("syllable_normalization") != "otoha_pinyin_v1"
        or not SHA256_RE.match(str(lex.get("sha256", "")))
        or int(lex.get("size_bytes", 0)) < OLEX_HEADER_SIZE
    ):
        raise ValueError("lexicon 字段不符合 OLEX v1 规范")
    if lex.get("rules_path") is not None and not SHA256_RE.match(str(lex.get("rules_sha256", ""))):
        raise ValueError("声明 lexicon.rules_path 时必须提供合法的 rules_sha256")

    if schema_path is not None and schema_path.is_file():
        try:
            import jsonschema  # type: ignore

            schema = json.loads(schema_path.read_text(encoding="utf-8"))
            jsonschema.Draft202012Validator(schema).validate(manifest)
        except ModuleNotFoundError:
            pass


def build_omp_v1_manifest(
    *,
    base_manifest: dict[str, Any],
    encoder_path: Path,
    decoder_path: Path,
    lm_head_path: Path,
    lexicon_path: Path,
    rules_path: Path | None,
    model_id: str,
    display_name: str,
    version: str,
    min_runtime_version: str,
    max_runtime_version: str | None,
    min_ort_api: int,
    neural_license: str,
    lexicon_license: str,
    lexicon_source: str,
    architecture: str | None,
    homepage: str,
    context_encoder_path: Path | None = None,
    context_null_k_path: Path | None = None,
) -> tuple[dict[str, Any], dict[str, Any]]:
    """构建历史 OMP v1.0 清单。"""
    cfg = dict(base_manifest["config"])
    tokens = list(base_manifest["tokens"])
    syllables = list(base_manifest["syllables"])
    cfg["tokens"] = len(tokens)
    cfg["syllables"] = len(syllables)
    engram = dict(base_manifest["engram"])
    encoder_engram = base_manifest.get("encoder_engram")
    has_enc_engram = encoder_engram is not None
    context_spec = base_manifest.get("context")
    has_context_v2 = context_spec is not None
    engram_mode = engram.get("mode") or cfg.get("engram_mode") or "hanzi"
    if engram_mode == "":
        engram_mode = "hanzi"
    engram["mode"] = engram_mode
    cfg["engram_mode"] = engram_mode

    enc_sha, enc_size = sha256_file(encoder_path)
    dec_sha, dec_size = sha256_file(decoder_path)
    lm_sha, lm_size = sha256_file(lm_head_path)
    expected_lm_bytes = (int(cfg["tokens"]) * int(cfg["hidden"]) + int(cfg["tokens"])) * 4
    if lm_size != expected_lm_bytes:
        raise ValueError(f"lm_head.bin 字节长度不匹配：预期 {expected_lm_bytes}，实际 {lm_size}")

    olex_info = inspect_olex(lexicon_path)
    check_syllable_coverage(syllables, olex_info)

    enc_in, enc_out, dec_in, dec_out = compute_io_names_v1(cfg, has_enc_engram, context_spec)
    caps = [
        "onnx_v2",
        "lm_head_f32",
        "decoder_engram_dual_modal" if engram_mode == "dual_modal" else "decoder_engram_hanzi",
        "olex_v1",
    ]
    if has_enc_engram:
        caps.append("encoder_engram")
    if has_context_v2:
        caps.append("context_v2")

    rules_sha = None
    rules_rel = None
    if rules_path is not None:
        rules_raw = rules_path.read_bytes()
        rules_doc = json.loads(rules_raw.decode("utf-8"))
        if int(rules_doc.get("rules_version", 0)) != 1:
            raise ValueError(f"lexicon_rules.json 的 rules_version 必须为 1：{rules_path}")
        rules_sha = hashlib.sha256(rules_raw).hexdigest()
        rules_rel = "lexicon_rules.json"
        caps.append("lexicon_rules_v1")

    default_policy: dict[str, Any] = {
        "single_syllable_classic_first": True,
        "enable_abbr_lattice": True,
        "enable_partial_tail": True,
        "max_classic_prefix_words": 4,
    }
    if isinstance(base_manifest.get("lexicon"), dict) and isinstance(
        base_manifest["lexicon"].get("policy"), dict
    ):
        default_policy.update(base_manifest["lexicon"]["policy"])

    combined_license = (
        neural_license
        if neural_license == lexicon_license
        else f"{neural_license} AND {lexicon_license}"
    )
    arch_str = architecture or infer_architecture_v1(cfg, engram, has_enc_engram, context_spec)

    components: dict[str, Any] = {
        "neural_license": neural_license,
        "encoder": {
            "path": "encoder.onnx",
            "sha256": enc_sha,
            "size_bytes": enc_size,
            "format": "onnx",
            "inputs": enc_in,
            "outputs": enc_out,
        },
        "decoder": {
            "path": "decoder.onnx",
            "sha256": dec_sha,
            "size_bytes": dec_size,
            "format": "onnx",
            "inputs": dec_in,
            "outputs": dec_out,
        },
        "lm_head": {
            "path": "lm_head.bin",
            "sha256": lm_sha,
            "size_bytes": lm_size,
            "format": "raw_f32_le",
            "layout": "weights_row_major_then_bias",
            "rows": int(cfg["tokens"]),
            "cols": int(cfg["hidden"]),
            "has_bias": True,
        },
    }
    if has_context_v2:
        if context_encoder_path is None or context_null_k_path is None:
            raise ValueError("context_v2 模型包必须同时提供 context_encoder_path 与 context_null_k_path")
        ctx_enc_sha, ctx_enc_size = sha256_file(context_encoder_path)
        ctx_nk_sha, ctx_nk_size = sha256_file(context_null_k_path)
        ctx_in, ctx_out = compute_context_io_names_v1(context_spec)
        layer_order = [f"enc_{int(l)}" for l in context_spec["enc_ctx_layers"]] + [
            f"dec_{int(l)}" for l in context_spec["dec_ctx_layers"]
        ]
        heads = int(cfg["heads"])
        head_dim = int(cfg["hidden"]) // heads
        components["context_encoder"] = {
            "path": "context_encoder.onnx",
            "sha256": ctx_enc_sha,
            "size_bytes": ctx_enc_size,
            "format": "onnx",
            "inputs": ctx_in,
            "outputs": ctx_out,
        }
        components["context_null_k"] = {
            "path": "context_null_k.bin",
            "sha256": ctx_nk_sha,
            "size_bytes": ctx_nk_size,
            "format": "raw_f32_le",
            "layers": len(layer_order),
            "layer_order": layer_order,
            "heads": heads,
            "head_dim": head_dim,
        }

    manifest: dict[str, Any] = {
        "spec_version": OMP_V1_SPEC_VERSION,
        "min_runtime_version": min_runtime_version,
        "min_ort_api": int(min_ort_api),
        "required_capabilities": caps,
        "metadata": {
            "model_id": model_id,
            "display_name": display_name,
            "version": version,
            "license": combined_license,
            "architecture": arch_str,
            "created_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "homepage": homepage,
        },
        "checkpoint_sha256": str(base_manifest["checkpoint_sha256"]).lower(),
        "step": int(base_manifest.get("step", 0)),
        "components": components,
        "lexicon": {
            "path": "lexicon.olex",
            "sha256": olex_info["sha256"],
            "size_bytes": olex_info["size_bytes"],
            "olex_version": olex_info["olex_version"],
            "required_sections": olex_info["sections"],
            "syllable_normalization": "otoha_pinyin_v1",
            "license": lexicon_license,
            "source": lexicon_source,
            "rules_path": rules_rel,
            "rules_sha256": rules_sha,
            "policy": default_policy,
        },
        "recommended_decoding": base_manifest.get(
            "recommended_decoding",
            {
                "beam_width": 3 if has_context_v2 else 5,
                "beam_prune_gap": 5.5,
                "second_sentence_margin": 0.65,
                "multipath_primary_score_threshold": -0.20,
                "extra_syllable_penalty": 0.15,
            },
        ),
        "config": cfg,
        "tokens": tokens,
        "syllables": syllables,
        "legal": {str(k): v for k, v in base_manifest["legal"].items()},
        "engram": engram,
    }
    if max_runtime_version:
        manifest["max_runtime_version"] = max_runtime_version
    if encoder_engram is not None:
        manifest["encoder_engram"] = encoder_engram
    if has_context_v2:
        manifest["context"] = context_spec
    for opt_k in ("quantization", "exporter", "checks"):
        if base_manifest.get(opt_k) is not None:
            manifest[opt_k] = base_manifest[opt_k]

    return manifest, olex_info


def write_manifest_and_complete(target_dir: Path, manifest: dict[str, Any]) -> str:
    """写入格式化的 manifest.json 与对应 spec=omp/<ver> 锚点的 COMPLETE 文件，返回清单 SHA-256。"""
    spec_ver = str(manifest["spec_version"])
    manifest_bytes = (json.dumps(manifest, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
    manifest_sha = hashlib.sha256(manifest_bytes).hexdigest()
    (target_dir / "manifest.json").write_bytes(manifest_bytes)
    (target_dir / "COMPLETE").write_text(
        f"spec=omp/{spec_ver}\nmanifest_sha256={manifest_sha}\n",
        encoding="utf-8",
    )
    return manifest_sha


def render_model_card_v2(
    manifest: dict[str, Any],
    olex_info: dict[str, Any],
    sae_patch_info: dict[str, Any] | None = None,
) -> str:
    """生成 OMP v2.0 自描述简体中文 MODEL_CARD.md（纯 Rust SIMD 原生引擎，无 ONNX Runtime 提及）。"""
    md = manifest["metadata"]
    arch = manifest["arch"]
    enc = arch["encoder"]
    dec = arch["decoder"]
    lex = manifest["lexicon"]
    comps = manifest["components"]
    quant = manifest.get("quantization") or {}
    caps = ", ".join(f"`{c}`" for c in manifest["required_capabilities"])
    quant_line = ""
    if quant:
        lq = quant.get("linear_quant", "unknown")
        eq = quant.get("engram_quant", "unknown")
        quant_line = f"- **量化配置**：线性层 `{lq}` · Engram `{eq}`\n"
    sae_line = ""
    if sae_patch_info is not None:
        site_desc = ", ".join(f"`{k}`({v})" for k, v in sorted(sae_patch_info["sites"].items()))
        sae_line = (
            f"- **内嵌稀疏 JumpReLU 特征补丁**：`sae_patch.safetensors`"
            f"（`{sae_patch_info['patch_name'] or 'custom'}` · 位点 {site_desc}）\n"
        )
    return (
        f"# Otoha OMP v{manifest['spec_version']} 原生自包含模型包（{md['display_name']}）\n\n"
        f"- **模型标识**：`{md['model_id']}`\n"
        f"- **标准版本**：`OMP {manifest['spec_version']}`（单文件 SafeTensors + 纯 Rust Native SIMD）\n"
        f"- **最低运行时要求**：`otoha-runtime >= {manifest['min_runtime_version']}`\n"
        f"- **必需能力**：{caps}\n"
        f"- **架构拓扑**：`{md.get('architecture', '')}`（`{enc['layers']}E{dec['layers']}D` · "
        f"`hidden={arch['hidden']}` · `max_length={arch['max_length']}`）\n"
        f"{quant_line}"
        f"- **词表规模**：`{arch['vocab_size']}` 汉字词元 · `{arch['syllable_vocab_size']}` 拼音音节\n"
        f"- **训练步数 / 源检查点**：`{manifest.get('step', 0)}` / `{manifest['checkpoint_sha256'][:16]}…`\n"
        f"- **强制内置基础词库**：OLEX v{lex['olex_version']}（{olex_info['single_chars']} 单字 / "
        f"{olex_info['phrases_2_4']} 词组 / {olex_info['s2t_entries']} 简繁 / {olex_info['emoji_entries']} Emoji；"
        f"可由外部 OLP v1.0 词库栈覆盖，卸载后自动回退）\n"
        f"{sae_line}"
        f"- **许可证声明**：整体 `{md['license']}`（神经权重 `weights.safetensors` 为 `{comps['neural_license']}`，"
        f"内置基础词库 `lexicon.olex` 为 `{lex['license']}`，详见包内 `LICENSE-NEURAL.txt`、`LICENSE-LEXICON.txt` 与 `NOTICE`）\n"
        f"- **项目主页**：{md.get('homepage', 'https://github.com/sakura-madoromi/otoha-ime')}\n\n"
        f"## 导入与校验方式\n\n"
        f"- **Otoha Studio**：打开「推理引擎 → 神经网络模型（OMP）」，直接导入单文件 `.omp` 归档即可自动校验并热激活。\n"
        f"- **命令行**：执行 `otohactl model import {md['model_id']}.omp --switch` 或 "
        f"`otoha-runtime check {md['model_id']}.omp`。\n"
    )


def render_model_card_v1(manifest: dict[str, Any], olex_info: dict[str, Any]) -> str:
    """生成历史 OMP v1.0 MODEL_CARD.md。"""
    md = manifest["metadata"]
    cfg = manifest["config"]
    lex = manifest["lexicon"]
    comps = manifest["components"]
    caps = ", ".join(f"`{c}`" for c in manifest["required_capabilities"])
    return (
        f"# Otoha OMP v{manifest['spec_version']} 归档模型包（{md['display_name']}）\n\n"
        f"- **模型标识**：`{md['model_id']}`\n"
        f"- **标准版本**：`OMP {manifest['spec_version']}`\n"
        f"- **最低运行时要求**：`OtohaRuntime >= {manifest['min_runtime_version']}`\n"
        f"- **必需能力**：{caps}\n"
        f"- **架构特征**：`{md.get('architecture', '')}`（`hidden={cfg['hidden']}` · "
        f"`decoder_layers={cfg['decoder_layers']}` · `max_length={cfg['max_length']}`）\n"
        f"- **词表规模**：`{cfg['tokens']}` 汉字词元 · `{cfg['syllables']}` 拼音音节\n"
        f"- **训练步数 / 源检查点**：`{manifest.get('step', 0)}` / `{manifest['checkpoint_sha256'][:16]}…`\n"
        f"- **内置经典词库**：OLEX v{lex['olex_version']}（{olex_info['single_chars']} 单字 / "
        f"{olex_info['phrases_2_4']} 词组 / {olex_info['s2t_entries']} 简繁 / {olex_info['emoji_entries']} Emoji）\n"
        f"- **许可证声明**：整体 `{md['license']}`（神经模型权重 `{comps['neural_license']}`，"
        f"内置经典词库 `{lex['license']}`，详见包内 `LICENSE-NEURAL.txt`、`LICENSE-LEXICON.txt` 与 `NOTICE`）\n"
        f"- **项目主页**：{md.get('homepage', 'https://github.com/sakura-madoromi/otoha-ime')}\n"
    )


def pack_deterministic_omp(stage_dir: Path, omp_out: Path, zstd_level: int) -> None:
    """将暂存目录扁平确定性打包为 `tar + zstd`（`.omp`），跨平台无所有者/时间戳漂移。"""
    tar_buf = io.BytesIO()
    with tarfile.open(fileobj=tar_buf, mode="w", format=tarfile.GNU_FORMAT) as tf:
        for item in sorted(stage_dir.rglob("*")):
            if not item.is_file():
                continue
            rel = item.relative_to(stage_dir).as_posix()
            info = tf.gettarinfo(str(item), arcname=rel)
            info.uid = 0
            info.gid = 0
            info.uname = ""
            info.gname = ""
            info.mtime = 0
            info.mode = 0o644
            with item.open("rb") as f:
                tf.addfile(info, f)
    tar_bytes = tar_buf.getvalue()

    omp_out.parent.mkdir(parents=True, exist_ok=True)
    tmp_omp = omp_out.with_name(f".{omp_out.name}.tmp.{id(tar_bytes)}")
    try:
        zstd_bin = shutil.which("zstd")
        if zstd_bin:
            proc = subprocess.run(
                [zstd_bin, "-T0", f"-{zstd_level}", "-q", "-f", "-o", str(tmp_omp)],
                input=tar_bytes,
                check=False,
                capture_output=True,
            )
            if proc.returncode != 0:
                raise RuntimeError(f"zstd 压缩失败：{proc.stderr.decode('utf-8', 'replace')}")
            tmp_omp.replace(omp_out)
            return

        try:
            from compression import zstd as py_zstd  # type: ignore

            tmp_omp.write_bytes(py_zstd.compress(tar_bytes, level=zstd_level))
            tmp_omp.replace(omp_out)
            return
        except ModuleNotFoundError:
            pass

        try:
            import zstandard  # type: ignore

            cctx = zstandard.ZstdCompressor(level=zstd_level)
            tmp_omp.write_bytes(cctx.compress(tar_bytes))
            tmp_omp.replace(omp_out)
            return
        except ModuleNotFoundError as exc:
            raise RuntimeError(
                "当前环境既无 zstd 命令，也不支持 Python compression.zstd / zstandard 模块"
            ) from exc
    finally:
        tmp_omp.unlink(missing_ok=True)


def resolve_lexicon(
    args: argparse.Namespace,
    src_dir: Path,
    tmp_root: Path,
    repo_root: Path,
) -> Path:
    """解析必填 OLEX v1 基础词库路径（优先 --lexicon，其次源目录 lexicon.olex，最后 --rime-dir 现场编译）。"""
    lex_src = args.lexicon
    if lex_src is None and (src_dir / "lexicon.olex").is_file():
        lex_src = src_dir / "lexicon.olex"
    if lex_src is None and args.rime_dir is not None:
        built_lex = tmp_root / "lexicon.olex"
        cmd = [
            sys.executable,
            str(repo_root / "tools/build_lexicon.py"),
            "--rime-dir",
            str(args.rime_dir),
            "--manifest",
            str(src_dir / "manifest.json"),
            "--out",
            str(built_lex),
        ]
        subprocess.run(cmd, check=True)
        lex_src = built_lex
    if lex_src is None or not lex_src.is_file():
        raise FileNotFoundError(
            "OMP 规范强制要求内嵌基础词库：源目录缺少 lexicon.olex，请通过 --lexicon 指定或 --rime-dir 现场编译"
        )
    return lex_src


def copy_license_files(repo_root: Path, stage_dir: Path) -> None:
    """拷贝神经权重许可证、词库许可证与第三方声明至暂存目录。"""
    apache_lic = repo_root / "packaging/licenses/LICENSE-APACHE-2.0.txt"
    gpl_lic = repo_root / "LICENSE"
    notice_src = repo_root / "NOTICE"
    if not apache_lic.is_file():
        raise FileNotFoundError(f"缺少神经权重许可证文件：{apache_lic}")
    if not gpl_lic.is_file():
        raise FileNotFoundError(f"缺少词库许可证文件：{gpl_lic}")
    shutil.copy2(apache_lic, stage_dir / "LICENSE-NEURAL.txt")
    shutil.copy2(gpl_lic, stage_dir / "LICENSE-LEXICON.txt")
    if notice_src.is_file():
        shutil.copy2(notice_src, stage_dir / "NOTICE")


def main() -> None:
    repo_root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, required=True, help="源模型目录（OMP v2.0 或历史 v1.0 目录）")
    parser.add_argument("--lexicon", type=Path, default=None, help="OLEX v1 词库文件路径（默认读取源目录 lexicon.olex）")
    parser.add_argument("--rime-dir", type=Path, default=None, help="可选：现场编译 OLEX 的 rime-ice 目录")
    parser.add_argument("--lexicon-rules", type=Path, default=None, help="可选：lexicon_rules.json 路径")
    parser.add_argument(
        "--sae-patch",
        type=Path,
        default=None,
        help="可选（仅 OMP v2.0）：内嵌稀疏 JumpReLU 特征补丁 sae_patch.safetensors 路径",
    )
    parser.add_argument("--model-id", type=str, default=None, help="模型唯一标识（默认取 manifest 或源目录名）")
    parser.add_argument("--display-name", type=str, default=None, help="人类可读展示名称覆写")
    parser.add_argument("--version", type=str, default=None, help="模型包发布版本号覆写")
    parser.add_argument(
        "--min-runtime-version",
        type=str,
        default=None,
        help="最低兼容 otoha-runtime SemVer 版本（OMP v2.0 默认 0.5.0-rc.1，v1.0 默认 0.4.0）",
    )
    parser.add_argument("--max-runtime-version", type=str, default=None, help="可选最高兼容运行时版本")
    parser.add_argument("--min-ort-api", type=int, default=DEFAULT_MIN_ORT_API, help="仅历史 OMP v1.0 使用")
    parser.add_argument("--neural-license", type=str, default="Apache-2.0", help="神经网络权重许可证")
    parser.add_argument("--lexicon-license", type=str, default="GPL-3.0-or-later", help="内置基础词库许可证")
    parser.add_argument("--lexicon-source", type=str, default=None, help="内置基础词库来源说明")
    parser.add_argument("--architecture", type=str, default=None, help="可选架构描述覆写")
    parser.add_argument(
        "--homepage",
        type=str,
        default="https://github.com/sakura-madoromi/otoha-ime",
        help="项目主页 URL",
    )
    parser.add_argument("--zstd-level", type=int, default=19, help="Zstandard 压缩等级（1-19，默认 19）")
    parser.add_argument(
        "--output-dir",
        type=Path,
        default=repo_root / "packaging/dist",
        help="输出 `.omp` 与 `.omp.sha256` 的目录",
    )
    parser.add_argument("--unpacked-dir", type=Path, default=None, help="可选：同时保留解压态 OMP 目录")
    parser.add_argument("--check-bin", type=Path, default=None, help="可选：打包后调用 otoha-runtime check 复检")
    args = parser.parse_args()

    src_dir = args.source.resolve()
    manifest_src = src_dir / "manifest.json"
    if not manifest_src.is_file():
        raise FileNotFoundError(f"源模型目录缺少 manifest.json：{src_dir}")
    base_manifest = json.loads(manifest_src.read_text(encoding="utf-8"))

    is_v2 = str(base_manifest.get("spec_version", "")) == OMP_V2_SPEC_VERSION or (
        src_dir / "weights.safetensors"
    ).is_file()

    base_md = base_manifest.get("metadata") if isinstance(base_manifest.get("metadata"), dict) else {}
    model_id = args.model_id or base_md.get("model_id") or src_dir.name
    display_name = args.display_name or base_md.get("display_name") or f"Otoha {model_id}"
    base_lex = base_manifest.get("lexicon") if isinstance(base_manifest.get("lexicon"), dict) else {}
    lexicon_source = args.lexicon_source or str(base_lex.get("source") or "rime-ice + OpenCC")

    with tempfile.TemporaryDirectory(prefix="otoha-omp-stage-") as tmp_root_str:
        tmp_root = Path(tmp_root_str)
        stage_dir = tmp_root / "pack"
        stage_dir.mkdir(parents=True, exist_ok=True)

        lex_src = resolve_lexicon(args, src_dir, tmp_root, repo_root)
        rules_src = args.lexicon_rules
        if rules_src is None and (src_dir / "lexicon_rules.json").is_file():
            rules_src = src_dir / "lexicon_rules.json"

        sae_patch_info: dict[str, Any] | None = None

        if is_v2:
            weights_src = src_dir / "weights.safetensors"
            if not weights_src.is_file():
                raise FileNotFoundError(f"OMP v2.0 源模型目录缺少 weights.safetensors：{src_dir}")

            version = args.version or str(base_md.get("version") or "2.0.0")
            min_rt = args.min_runtime_version or DEFAULT_MIN_RUNTIME_V2

            shutil.copy2(weights_src, stage_dir / "weights.safetensors")
            shutil.copy2(lex_src, stage_dir / "lexicon.olex")
            if rules_src is not None:
                shutil.copy2(rules_src, stage_dir / "lexicon_rules.json")

            sae_src = args.sae_patch
            if sae_src is None and (src_dir / "sae_patch.safetensors").is_file():
                sae_src = src_dir / "sae_patch.safetensors"
            if sae_src is not None:
                if not sae_src.is_file():
                    raise FileNotFoundError(f"指定的 --sae-patch 文件不存在：{sae_src}")
                sae_patch_info = validate_sae_patch(
                    sae_src, str(base_manifest["checkpoint_sha256"]).lower()
                )
                shutil.copy2(sae_src, stage_dir / "sae_patch.safetensors")

            manifest, olex_info, _weights_info = build_omp_v2_manifest(
                base_manifest=base_manifest,
                weights_path=stage_dir / "weights.safetensors",
                lexicon_path=stage_dir / "lexicon.olex",
                rules_path=(stage_dir / "lexicon_rules.json") if rules_src is not None else None,
                model_id=model_id,
                display_name=display_name,
                version=version,
                min_runtime_version=min_rt,
                max_runtime_version=args.max_runtime_version,
                neural_license=args.neural_license,
                lexicon_license=args.lexicon_license,
                lexicon_source=lexicon_source,
                architecture=args.architecture,
                homepage=args.homepage,
            )

            schema_path = repo_root / "schema/otoha-model-manifest-v2.schema.json"
            validate_omp_v2_manifest(manifest, schema_path=schema_path)
            write_manifest_and_complete(stage_dir, manifest)
            copy_license_files(repo_root, stage_dir)
            (stage_dir / "MODEL_CARD.md").write_text(
                render_model_card_v2(manifest, olex_info, sae_patch_info=sae_patch_info),
                encoding="utf-8",
            )
            spec_version_out = OMP_V2_SPEC_VERSION
        else:
            for req_file in ("encoder.onnx", "decoder.onnx", "lm_head.bin"):
                if not (src_dir / req_file).is_file():
                    raise FileNotFoundError(f"历史 OMP v1.0 源模型目录缺少 {req_file}：{src_dir}")
            version = args.version or str(base_md.get("version") or "1.0.0")
            min_rt = args.min_runtime_version or DEFAULT_MIN_RUNTIME_V1

            for fname in ("encoder.onnx", "decoder.onnx", "lm_head.bin"):
                shutil.copy2(src_dir / fname, stage_dir / fname)
            ctx_enc_stage: Path | None = None
            ctx_nk_stage: Path | None = None
            if base_manifest.get("context") is not None:
                for ctx_fname in ("context_encoder.onnx", "context_null_k.bin"):
                    if not (src_dir / ctx_fname).is_file():
                        raise FileNotFoundError(f"context_v2 源目录缺少必需部件 {ctx_fname}：{src_dir}")
                    shutil.copy2(src_dir / ctx_fname, stage_dir / ctx_fname)
                ctx_enc_stage = stage_dir / "context_encoder.onnx"
                ctx_nk_stage = stage_dir / "context_null_k.bin"
            shutil.copy2(lex_src, stage_dir / "lexicon.olex")
            if rules_src is not None:
                shutil.copy2(rules_src, stage_dir / "lexicon_rules.json")

            manifest, olex_info = build_omp_v1_manifest(
                base_manifest=base_manifest,
                encoder_path=stage_dir / "encoder.onnx",
                decoder_path=stage_dir / "decoder.onnx",
                lm_head_path=stage_dir / "lm_head.bin",
                lexicon_path=stage_dir / "lexicon.olex",
                rules_path=(stage_dir / "lexicon_rules.json") if rules_src is not None else None,
                model_id=model_id,
                display_name=display_name,
                version=version,
                min_runtime_version=min_rt,
                max_runtime_version=args.max_runtime_version,
                min_ort_api=args.min_ort_api,
                neural_license=args.neural_license,
                lexicon_license=args.lexicon_license,
                lexicon_source=lexicon_source,
                architecture=args.architecture,
                homepage=args.homepage,
                context_encoder_path=ctx_enc_stage,
                context_null_k_path=ctx_nk_stage,
            )

            schema_path = repo_root / "schema/otoha-model-manifest.schema.json"
            validate_omp_v1_manifest(manifest, schema_path=schema_path)
            write_manifest_and_complete(stage_dir, manifest)
            copy_license_files(repo_root, stage_dir)
            (stage_dir / "MODEL_CARD.md").write_text(
                render_model_card_v1(manifest, olex_info),
                encoding="utf-8",
            )
            spec_version_out = OMP_V1_SPEC_VERSION

        if args.unpacked_dir is not None:
            out_unpacked = args.unpacked_dir.resolve()
            if out_unpacked.exists():
                raise FileExistsError(f"目标解压目录已存在（禁止原地覆盖）：{out_unpacked}")
            shutil.copytree(stage_dir, out_unpacked)

        omp_out = args.output_dir.resolve() / f"{model_id}.omp"
        pack_deterministic_omp(stage_dir, omp_out, zstd_level=args.zstd_level)
        omp_sha, omp_size = sha256_file(omp_out)
        sha_file = args.output_dir.resolve() / f"{model_id}.omp.sha256"
        sha_file.write_text(f"{omp_sha}  {omp_out.name}\n", encoding="utf-8")

        if args.check_bin is not None:
            subprocess.run([str(args.check_bin), "check", str(omp_out)], check=True)

        result: dict[str, Any] = {
            "ok": True,
            "spec_version": spec_version_out,
            "model_id": model_id,
            "min_runtime_version": manifest["min_runtime_version"],
            "omp_path": str(omp_out),
            "omp_size_bytes": omp_size,
            "omp_sha256": omp_sha,
            "sha256_file": str(sha_file),
            "required_capabilities": manifest["required_capabilities"],
        }
        if sae_patch_info is not None:
            result["sae_patch"] = sae_patch_info
        print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
