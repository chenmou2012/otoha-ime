#!/usr/bin/env python3
"""Otoha 扁平二进制词库（OLEX v1）离线编译器。

许可证：GPL-3.0-or-later（程序与编译产物基于 rime-ice GPL-3.0 词库与 Apache-2.0 OpenCC 简繁映射）。

将 rime-ice 的 cn_dicts（8105、41448、base、ext）、opencc/emoji.txt 以及 OpenCC s2t
编译为紧凑的 8 字节对齐小端序二进制文件（otoha-lexicon.bin），使 otoha-runtime 运行时
摆脱对 rime-ice、Rime prism/table 与 Lua 脚本的依赖。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import struct
from collections import defaultdict
from pathlib import Path

MAGIC = b"OLEX"
VERSION = 1
FLAG_HAS_S2T = 1 << 0
FLAG_HAS_EMOJI = 1 << 1
FLAG_HAS_ABBR_INDEX = 1 << 2

SEC_SYLLABLE_STRINGS = 1
SEC_SINGLE_CHAR_INDEX = 2
SEC_SINGLE_CHARS = 3
SEC_PHRASES_2_4 = 4
SEC_S2T_MAP = 5
SEC_EMOJI_MAP = 6
SEC_STRING_POOL = 7
SEC_PHRASE_ABBR_INDEX = 8


def is_hanzi_char(ch: str) -> bool:
    """判断单个字符是否为汉字（含常见扩展区与〇）。"""
    cp = ord(ch)
    return (
        (0x4E00 <= cp <= 0x9FFF)
        or (0x3400 <= cp <= 0x4DBF)
        or (0x20000 <= cp <= 0x2A6DF)
        or (0x2A700 <= cp <= 0x2B73F)
        or (0x2B740 <= cp <= 0x2B81F)
        or (0x2B820 <= cp <= 0x2CEAF)
        or cp == 0x3007
    )


def is_pure_hanzi(s: str) -> bool:
    """判断字符串是否全部由汉字组成。"""
    return bool(s) and all(is_hanzi_char(ch) for ch in s)


def normalize_syllable(raw: str) -> str:
    """归一化拼音音节（统一使用 nve/lve/nv/lv 表示 ü）。"""
    s = raw.strip().lower()
    if s in ("nve", "lve"):
        return s
    s = s.replace("ü", "v").replace("u:", "v")
    if s in ("nue", "lue"):
        return s[0] + "ve"
    return s


def pack_phrase_key(syl_ids: tuple[int, ...]) -> int:
    """将 2–4 个音节 ID 压缩进单个 u64 排序键，不同字长的区间严格互不重叠。"""
    n = len(syl_ids)
    assert 2 <= n <= 4
    s0 = syl_ids[0]
    s1 = syl_ids[1]
    s2 = syl_ids[2] if n >= 3 else 0
    s3 = syl_ids[3] if n >= 4 else 0
    return (n << 60) | (s0 << 45) | (s1 << 30) | (s2 << 15) | s3


def pack_abbr_key(first_bytes: list[int]) -> int:
    """将 2–4 个音节首字母（a..z 映射为 1..26）与词长压缩进单个 u32 倒排键。"""
    n = len(first_bytes)
    assert 2 <= n <= 4
    c0 = first_bytes[0] - 96
    c1 = first_bytes[1] - 96
    c2 = (first_bytes[2] - 96) if n >= 3 else 0
    c3 = (first_bytes[3] - 96) if n >= 4 else 0
    assert 1 <= c0 <= 26 and 1 <= c1 <= 26
    assert (n < 3) or (1 <= c2 <= 26)
    assert (n < 4) or (1 <= c3 <= 26)
    return (n << 20) | (c0 << 15) | (c1 << 10) | (c2 << 5) | c3


def parse_rime_dict_entries(path: Path):
    """流式读取 Rime .dict.yaml 词库正文，逐条产出 (词条, 音节列表, 权重)。"""
    in_body = False
    with path.open("r", encoding="utf-8") as fh:
        for line in fh:
            if not in_body:
                if line.strip() == "...":
                    in_body = True
                continue
            s = line.strip()
            if not s or s.startswith("#"):
                continue
            parts = s.split("\t")
            if len(parts) < 2:
                continue
            text = parts[0].strip()
            syls = [normalize_syllable(x) for x in parts[1].strip().split() if x.strip()]
            weight = 1
            if len(parts) >= 3:
                w_raw = parts[2].strip().rstrip("%")
                try:
                    weight = max(1, int(float(w_raw)))
                except ValueError:
                    weight = 1
            yield text, syls, weight


def parse_emoji_txt(path: Path) -> dict[str, str]:
    """解析 rime-ice 的 opencc/emoji.txt，每个触发词最多保留 3 个常用 Emoji。"""
    out: dict[str, str] = {}
    if not path.is_file():
        return out
    with path.open("r", encoding="utf-8") as fh:
        for line in fh:
            s = line.strip()
            if not s or s.startswith("#") or "\t" not in s:
                continue
            key, val = s.split("\t", 1)
            key = key.strip()
            if not is_pure_hanzi(key) or len(key) > 4:
                continue
            tokens = [tok for tok in val.strip().split() if tok and tok != key]
            if not tokens:
                continue
            out[key] = " ".join(tokens[:3])
    return out


def build_s2t_map(all_chars: set[str], phrases: list[str]) -> dict[str, str]:
    """提取紧凑的 OpenCC s2t 单字与词组差异映射表（仅存与逐字直转不同的词组特例）。"""
    try:
        import opencc  # type: ignore
    except ImportError:
        return {}
    cc = opencc.OpenCC("s2t")
    char_map: dict[str, str] = {}
    for ch in sorted(all_chars):
        trad = cc.convert(ch)
        if trad and trad != ch:
            char_map[ch] = trad
    s2t = dict(char_map)
    for phrase in phrases:
        if len(phrase) < 2 or len(phrase) > 4:
            continue
        trad = cc.convert(phrase)
        naive = "".join(char_map.get(c, c) for c in phrase)
        if trad and trad != naive:
            s2t[phrase] = trad
    return s2t


class StringPool:
    """去重 UTF-8 字符串池，多个段复用同一偏移以压缩二进制体积。"""

    def __init__(self) -> None:
        self.buf = bytearray()
        self.index: dict[bytes, tuple[int, int]] = {}

    def intern(self, s: str) -> tuple[int, int]:
        b = s.encode("utf-8")
        hit = self.index.get(b)
        if hit is not None:
            return hit
        off = len(self.buf)
        self.buf.extend(b)
        pair = (off, len(b))
        self.index[b] = pair
        return pair


def align8(buf: bytearray) -> None:
    """按 8 字节边界补零对齐，确保 mmap 切片读取对齐友好。"""
    rem = len(buf) & 7
    if rem:
        buf.extend(b"\x00" * (8 - rem))


def main() -> None:
    ap = argparse.ArgumentParser(description="构建 Otoha OLEX v1 零拷贝二进制词库")
    ap.add_argument(
        "--rime-dir",
        type=Path,
        default=Path.home() / ".local/share/fcitx5/rime",
        help="包含 rime-ice cn_dicts/ 与 opencc/emoji.txt 的目录",
    )
    ap.add_argument(
        "--manifest",
        type=Path,
        default=Path.home() / ".local/share/otoha/model/manifest.json",
        help="可选的 Otoha 模型 manifest.json，用于对齐全部合法音节",
    )
    ap.add_argument(
        "--out",
        type=Path,
        default=Path.home() / ".local/share/otoha/otoha-lexicon.bin",
        help="输出的 otoha-lexicon.bin 路径",
    )
    ap.add_argument(
        "--min-ext-weight",
        type=int,
        default=50,
        help="ext.dict.yaml 的最低权重门槛（过滤极低频长尾词以保持紧凑）",
    )
    ap.add_argument(
        "--max-phrases",
        type=int,
        default=260_000,
        help="按权重降序保留的 2–4 字词条上限",
    )
    args = ap.parse_args()

    cn_dicts = args.rime_dir / "cn_dicts"
    dict_8105 = cn_dicts / "8105.dict.yaml"
    dict_41448 = cn_dicts / "41448.dict.yaml"
    dict_base = cn_dicts / "base.dict.yaml"
    dict_ext = cn_dicts / "ext.dict.yaml"
    for req in (dict_8105, dict_base):
        if not req.is_file():
            raise SystemExit(f"缺少必需的词库源文件：{req}")

    # 1. 从模型 manifest.json 与 8105 常用字表初始化完整合法音节表。
    syllables_set: set[str] = set()
    if args.manifest.is_file():
        manifest = json.loads(args.manifest.read_text(encoding="utf-8"))
        for s in manifest.get("syllables", []):
            if s.isascii() and s.isalpha() and s.islower():
                syllables_set.add(normalize_syllable(s))

    # 2. 载入 8105 常用规范单字与 41448 生僻扩展单字。
    single_chars: dict[tuple[str, str], int] = {}
    all_hanzi: set[str] = set()

    for ch, syls, weight in parse_rime_dict_entries(dict_8105):
        if len(ch) != 1 or not is_hanzi_char(ch) or len(syls) != 1:
            continue
        syl = syls[0]
        if not (syl.isascii() and syl.isalpha() and 1 <= len(syl) <= 6):
            continue
        syllables_set.add(syl)
        all_hanzi.add(ch)
        key = (syl, ch)
        # 确保 8105 常用规范字排在 41448 生僻字前面。
        boosted = min(0xFFFF_FFFF, weight + 1000)
        if boosted > single_chars.get(key, 0):
            single_chars[key] = boosted

    if dict_41448.is_file():
        for ch, syls, weight in parse_rime_dict_entries(dict_41448):
            if len(ch) != 1 or not is_hanzi_char(ch) or len(syls) != 1:
                continue
            syl = syls[0]
            if syl not in syllables_set:
                continue
            all_hanzi.add(ch)
            key = (syl, ch)
            if key not in single_chars:
                single_chars[key] = min(999, max(1, weight))

    # 为全部音节分配确定性的 1-based 排序 ID（0 保留作空槽哨兵）。
    syllables = sorted(syllables_set)
    if len(syllables) > 32700:
        raise SystemExit("音节表异常膨胀，已中止编译")
    syl_to_id = {s: idx + 1 for idx, s in enumerate(syllables)}

    # 3. 载入 base.dict.yaml 与过滤后的 ext.dict.yaml 中的 2–4 字纯汉字词条。
    phrases_map: dict[tuple[tuple[int, ...], str], int] = {}

    def ingest_phrases(path: Path, min_weight: int, bonus: int) -> None:
        if not path.is_file():
            return
        for text, syls, weight in parse_rime_dict_entries(path):
            if weight < min_weight:
                continue
            n = len(text)
            if n < 2 or n > 4 or len(syls) != n or not is_pure_hanzi(text):
                continue
            ids = []
            ok = True
            for sy in syls:
                sid = syl_to_id.get(sy)
                if sid is None:
                    ok = False
                    break
                ids.append(sid)
            if not ok:
                continue
            key = (tuple(ids), text)
            w = min(0xFFFF_FFFF, weight + bonus)
            if w > phrases_map.get(key, 0):
                phrases_map[key] = w

    ingest_phrases(dict_base, min_weight=1, bonus=100)
    ingest_phrases(dict_ext, min_weight=args.min_ext_weight, bonus=0)

    phrase_items = list(phrases_map.items())
    if len(phrase_items) > args.max_phrases:
        phrase_items.sort(key=lambda kv: (-kv[1], kv[0][1]))
        phrase_items = phrase_items[: args.max_phrases]

    # 按 (压缩音节键升序, 权重降序, 词条字典序) 排序，便于 Rust 侧二分与前缀区间扫描。
    packed_phrases = [
        (pack_phrase_key(ids), len(ids), text, weight) for (ids, text), weight in phrase_items
    ]
    packed_phrases.sort(key=lambda row: (row[0], -row[3], row[2]))

    # 4. 生成简繁映射表与 Emoji 映射表。
    unique_phrase_texts = list({row[2] for row in packed_phrases})
    s2t_map = build_s2t_map(all_hanzi, unique_phrase_texts)
    emoji_map = parse_emoji_txt(args.rime_dir / "opencc" / "emoji.txt")

    # 5. 拼装各二进制段并复用去重字符串池。
    pool = StringPool()

    # 段 1：音节字符串表（下标 0 为空，1..=N 对应各音节）
    sec1 = bytearray()
    sec1.extend(struct.pack("<II", 0, 0))
    for s in syllables:
        off, ln = pool.intern(s)
        sec1.extend(struct.pack("<II", off, ln))

    # 段 2 & 段 3：单字索引表与单字条目表
    by_syl: dict[int, list[tuple[str, int]]] = defaultdict(list)
    for (syl, ch), w in single_chars.items():
        by_syl[syl_to_id[syl]].append((ch, w))

    sec2 = bytearray()
    sec3 = bytearray()
    sec2.extend(struct.pack("<II", 0, 0))
    single_count = 0
    for sid in range(1, len(syllables) + 1):
        rows = by_syl.get(sid, [])
        rows.sort(key=lambda r: (-r[1], r[0]))
        start_idx = single_count
        sec2.extend(struct.pack("<II", start_idx, len(rows)))
        for ch, w in rows:
            off, ln = pool.intern(ch)
            sec3.extend(struct.pack("<IHHI", off, ln, 0, w))
            single_count += 1

    # 段 4：2–4 字词条表（每条 20 字节：key u64, off u32, len u16, syl_len u8, pad u8, weight u32）
    sec4 = bytearray()
    for pkey, slen, text, weight in packed_phrases:
        off, ln = pool.intern(text)
        sec4.extend(struct.pack("<QIHBBI", pkey, off, ln, slen, 0, weight))

    # 段 5：简繁映射表（每条 12 字节：key_off u32, val_off u32, key_len u16, val_len u16）
    sec5 = bytearray()
    s2t_items = sorted(s2t_map.items(), key=lambda kv: kv[0].encode("utf-8"))
    for k, v in s2t_items:
        ko, kl = pool.intern(k)
        vo, vl = pool.intern(v)
        sec5.extend(struct.pack("<IIHH", ko, vo, kl, vl))

    # 段 6：Emoji 映射表（每条 12 字节）
    sec6 = bytearray()
    emoji_items = sorted(emoji_map.items(), key=lambda kv: kv[0].encode("utf-8"))
    for k, v in emoji_items:
        ko, kl = pool.intern(k)
        vo, vl = pool.intern(v)
        sec6.extend(struct.pack("<IIHH", ko, vo, kl, vl))

    # 段 7：紧凑 UTF-8 字符串池
    sec7 = bytes(pool.buf)

    # 段 8：2–4 字词声母倒排索引（每条 8 字节：abbr_key u32, phrase_idx u32）
    # 同桶按词条权重降序排列，支持全拼简码与简全混拼的快速二分与局部扫描。
    abbr_rows: list[tuple[int, int, int]] = []
    for phrase_idx, (pkey, slen, _text, weight) in enumerate(packed_phrases):
        sids = [
            (pkey >> 45) & 0x7FFF,
            (pkey >> 30) & 0x7FFF,
            (pkey >> 15) & 0x7FFF,
            pkey & 0x7FFF,
        ][:slen]
        firsts = [ord(syllables[sid - 1][0]) for sid in sids]
        abbr_rows.append((pack_abbr_key(firsts), -weight, phrase_idx))
    abbr_rows.sort()
    sec8 = bytearray()
    for akey, _neg_w, phrase_idx in abbr_rows:
        sec8.extend(struct.pack("<II", akey, phrase_idx))

    sections = [
        (SEC_SYLLABLE_STRINGS, len(syllables) + 1, bytes(sec1)),
        (SEC_SINGLE_CHAR_INDEX, len(syllables) + 1, bytes(sec2)),
        (SEC_SINGLE_CHARS, single_count, bytes(sec3)),
        (SEC_PHRASES_2_4, len(packed_phrases), bytes(sec4)),
        (SEC_S2T_MAP, len(s2t_items), bytes(sec5)),
        (SEC_EMOJI_MAP, len(emoji_items), bytes(sec6)),
        (SEC_STRING_POOL, len(sec7), sec7),
        (SEC_PHRASE_ABBR_INDEX, len(abbr_rows), bytes(sec8)),
    ]

    header_size = 64
    dir_size = len(sections) * 24
    body = bytearray()
    body.extend(b"\x00" * dir_size)
    align8(body)

    dir_entries = bytearray()
    for kind, count, payload in sections:
        align8(body)
        abs_off = header_size + len(body)
        body.extend(payload)
        dir_entries.extend(struct.pack("<IQQI", kind, abs_off, len(payload), count))

    body[0:dir_size] = dir_entries
    digest = hashlib.sha256(body).digest()

    flags = 0
    if s2t_items:
        flags |= FLAG_HAS_S2T
    if emoji_items:
        flags |= FLAG_HAS_EMOJI
    if abbr_rows:
        flags |= FLAG_HAS_ABBR_INDEX

    header = struct.pack(
        "<4sIIII12s32s",
        MAGIC,
        VERSION,
        flags,
        len(syllables),
        len(sections),
        b"\x00" * 12,
        digest,
    )
    assert len(header) == header_size

    args.out.parent.mkdir(parents=True, exist_ok=True)
    tmp = args.out.with_suffix(".bin.new")
    with tmp.open("wb") as out_fh:
        out_fh.write(header)
        out_fh.write(body)
    tmp.chmod(0o644)
    tmp.replace(args.out)

    sha_hex = hashlib.sha256(header + body).hexdigest()
    args.out.with_suffix(".sha256").write_text(f"{sha_hex}  {args.out.name}\n", encoding="utf-8")

    summary = {
        "output": str(args.out),
        "size_bytes": len(header) + len(body),
        "size_mib": round((len(header) + len(body)) / (1024 * 1024), 2),
        "syllables": len(syllables),
        "single_chars": single_count,
        "phrases_2_4": len(packed_phrases),
        "abbr_index_entries": len(abbr_rows),
        "s2t_entries": len(s2t_items),
        "emoji_entries": len(emoji_items),
        "string_pool_bytes": len(sec7),
        "sha256": sha_hex,
    }
    print(json.dumps(summary, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
