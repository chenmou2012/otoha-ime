//! 单文件 `.omp`（`tar + zstd`）模型归档纯 Rust 流式安全解包器。
//!
//! 许可证：GPL-3.0-or-later
//! 强制校验路径穿越、文件类型、单文件及总未压缩体积上限，防止恶意归档与解压炸弹。

use anyhow::{Context, Result, bail, ensure};
use ruzstd::decoding::StreamingDecoder;
use std::{
    fs::{self, File},
    io::{self, BufReader, Read},
    path::{Component, Path, PathBuf},
};
use tar::{Archive, EntryType};

/// Zstandard 标准帧魔数（小端 0xFD2FB528）。
pub const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];
/// 归档安全门禁：最大条目数、单文件上限与总未压缩字节上限。
pub const MAX_ARCHIVE_ENTRIES: usize = 64;
pub const MAX_SINGLE_FILE_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_TOTAL_UNCOMPRESSED_BYTES: u64 = 512 * 1024 * 1024;

/// 判断路径是否为 `.omp`（`tar + zstd`）模型归档文件。
pub fn is_omp_archive(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".omp") || lower.ends_with(".tar.zst") {
            return true;
        }
    }
    if let Ok(mut f) = File::open(path) {
        let mut magic = [0u8; 4];
        if f.read_exact(&mut magic).is_ok() && magic == ZSTD_MAGIC {
            return true;
        }
    }
    false
}

fn sanitize_archive_rel_path(path: &Path) -> Result<PathBuf> {
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                ensure!(
                    !s.is_empty() && !s.contains(':') && !s.contains('\\'),
                    "归档内包含非法文件名：{s}"
                );
                clean.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("归档内检测到非法路径穿越：{}", path.display());
            }
        }
    }
    Ok(clean)
}

/// 将 `.omp`（`tar + zstd`）归档流式安全解压到全新空目录 `dest_dir`。
///
/// 若归档外包了唯一顶层目录（内含 `manifest.json` 与 `COMPLETE`），将自动剥离该顶层目录。
pub fn extract_omp_to_dir(omp_path: &Path, dest_dir: &Path) -> Result<()> {
    ensure!(omp_path.is_file(), "归档文件不存在：{}", omp_path.display());
    fs::create_dir_all(dest_dir)?;

    let file = File::open(omp_path)
        .with_context(|| format!("无法打开 OMP 模型归档：{}", omp_path.display()))?;
    let mut reader = BufReader::new(file);
    let decoder = StreamingDecoder::new(&mut reader)
        .map_err(|e| anyhow::anyhow!("无法初始化 Zstandard 解码器：{e}"))?;
    let mut archive = Archive::new(decoder);

    let mut entry_count: usize = 0;
    let mut total_bytes: u64 = 0;

    for entry_res in archive.entries().context("读取 OMP 归档 tar 条目失败")? {
        let entry = entry_res.context("解析 OMP 归档条目失败")?;
        entry_count += 1;
        ensure!(
            entry_count <= MAX_ARCHIVE_ENTRIES,
            "OMP 归档条目数量超过安全上限（最多 {MAX_ARCHIVE_ENTRIES} 项）"
        );

        let etype = entry.header().entry_type();
        ensure!(
            matches!(etype, EntryType::Regular | EntryType::Directory),
            "OMP 归档仅允许普通文件与目录，拒绝条目类型：{:?}",
            etype
        );

        let raw_path = entry.path().context("读取归档条目路径失败")?;
        let rel = sanitize_archive_rel_path(&raw_path)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let target = dest_dir.join(&rel);

        if etype == EntryType::Directory {
            fs::create_dir_all(&target)?;
            continue;
        }

        let declared_size = entry.size();
        ensure!(
            declared_size <= MAX_SINGLE_FILE_BYTES,
            "OMP 归档单文件体积超限：{} ({declared_size} 字节)",
            rel.display()
        );

        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out_file = File::create(&target)
            .with_context(|| format!("创建解压目标文件失败：{}", target.display()))?;
        let remaining_budget = MAX_TOTAL_UNCOMPRESSED_BYTES.saturating_sub(total_bytes);
        let entry_cap = remaining_budget.min(MAX_SINGLE_FILE_BYTES);
        // 多读 1 字节作为超限哨兵，防止声明长度造假的解压炸弹绕过上限。
        let mut limited = entry.take(entry_cap.saturating_add(1));
        let written = io::copy(&mut limited, &mut out_file)?;
        ensure!(
            written <= entry_cap,
            "OMP 归档解压总体积超过安全上限（最多 {} MiB）",
            MAX_TOTAL_UNCOMPRESSED_BYTES / (1024 * 1024)
        );
        total_bytes = total_bytes.saturating_add(written);
    }

    // 兼容外包单顶层目录的归档：若根目录无 manifest.json 且仅有唯一子目录含 manifest.json，则提平。
    if !dest_dir.join("manifest.json").is_file() {
        let mut top_entries = Vec::new();
        for e in fs::read_dir(dest_dir)? {
            top_entries.push(e?.path());
        }
        if top_entries.len() == 1
            && top_entries[0].is_dir()
            && top_entries[0].join("manifest.json").is_file()
        {
            let inner = top_entries.pop().unwrap();
            let tmp_inner = dest_dir.join(".omp_unwrap_stage");
            fs::rename(&inner, &tmp_inner)?;
            for item in fs::read_dir(&tmp_inner)? {
                let src = item?.path();
                let name = src.file_name().context("无效子文件名")?;
                fs::rename(&src, dest_dir.join(name))?;
            }
            fs::remove_dir_all(&tmp_inner)?;
        }
    }

    Ok(())
}

/// 临时解包或暂存目录 RAII 守卫：未调用 `persist_to` 时自动清理临时目录。
pub struct StagedModelDir {
    path: PathBuf,
    temp: bool,
}

impl StagedModelDir {
    /// 统一准备待校验目录：若源路径为 `.omp` 归档则解包至临时目录，若为目录则直接引用。
    pub fn open_for_check(src: &Path) -> Result<Self> {
        if src.is_dir() {
            return Ok(Self {
                path: src.to_path_buf(),
                temp: false,
            });
        }
        ensure!(
            is_omp_archive(src),
            "输入路径既不是合法模型目录，也不是 .omp 归档：{}",
            src.display()
        );
        let tmp = std::env::temp_dir().join(format!(
            "otoha-omp-check-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        if let Err(e) = extract_omp_to_dir(src, &tmp) {
            let _ = fs::remove_dir_all(&tmp);
            return Err(e);
        }
        Ok(Self {
            path: tmp,
            temp: true,
        })
    }

    /// 在目标模型仓库下创建独立暂存目录并解包 `.omp`（或深拷贝源目录），用于原子导入。
    pub fn stage_for_import(src: &Path, models_root: &Path) -> Result<Self> {
        fs::create_dir_all(models_root)?;
        if src.is_dir()
            && let (Ok(src_canon), Ok(root_canon)) =
                (fs::canonicalize(src), fs::canonicalize(models_root))
        {
            ensure!(
                !root_canon.starts_with(&src_canon),
                "不能将模型仓库目录或其上级目录直接导入自身：{}",
                src.display()
            );
        }
        let tmp = models_root.join(format!(".omp-importing-{}", uuid::Uuid::new_v4()));
        let res = if is_omp_archive(src) {
            extract_omp_to_dir(src, &tmp)
        } else if src.is_dir() {
            copy_dir_flat_safe(src, &tmp)
        } else {
            bail!("不支持的导入来源（请提供 .omp 文件或已解压模型目录）：{}", src.display());
        };
        if let Err(e) = res {
            let _ = fs::remove_dir_all(&tmp);
            return Err(e);
        }
        Ok(Self {
            path: tmp,
            temp: true,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 将暂存目录原子落盘到最终模型目录；若目标已存在则先移至同级备份并在失败时回滚。
    pub fn persist_to(mut self, dst: &Path) -> Result<()> {
        ensure!(self.temp, "非临时暂存目录不能调用 persist_to");
        let backup = if dst.exists() {
            let parent = dst.parent().context("目标模型目录缺少父目录")?;
            let bk = parent.join(format!(".omp-backup-{}", uuid::Uuid::new_v4()));
            fs::rename(dst, &bk)?;
            Some(bk)
        } else {
            None
        };
        match fs::rename(&self.path, dst) {
            Ok(()) => {
                self.temp = false;
                if let Some(bk) = backup {
                    let _ = fs::remove_dir_all(&bk);
                }
                Ok(())
            }
            Err(e) => {
                if let Some(bk) = backup {
                    let _ = fs::rename(&bk, dst);
                }
                Err(e.into())
            }
        }
    }
}

impl Drop for StagedModelDir {
    fn drop(&mut self) {
        if self.temp {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn copy_dir_flat_safe(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    let mut count = 0usize;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let fname = entry.file_name();
        if let Some(name) = fname.to_str()
            && (name.starts_with(".omp-importing-") || name.starts_with(".omp-backup-"))
        {
            continue;
        }
        let ftype = entry.file_type()?;
        if ftype.is_symlink() {
            continue;
        }
        count += 1;
        ensure!(count <= MAX_ARCHIVE_ENTRIES, "模型目录文件数量超限");
        let from = entry.path();
        let to = dst.join(fname);
        if ftype.is_dir() {
            copy_dir_flat_safe(&from, &to)?;
        } else if ftype.is_file() {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造标准 RFC 8878 Zstandard 原始未压缩块帧（无外部 zstd 工具依赖，纯测试辅助）。
    fn wrap_zstd_raw_frame(payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(payload.len() + 32);
        // 魔数
        out.extend_from_slice(&ZSTD_MAGIC);
        // Frame_Header_Descriptor: Single_Segment_Flag=1 (0x20), FCS_Field_Size=2 (4 bytes -> 0x80) => 0xA0
        out.push(0xA0);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        // 按 128 KiB 块切分为 Raw_Block (type=0)
        const MAX_BLOCK: usize = 128 * 1024;
        let mut off = 0usize;
        loop {
            let chunk_len = (payload.len() - off).min(MAX_BLOCK);
            let last = u32::from(off + chunk_len >= payload.len());
            let hdr: u32 = last | ((chunk_len as u32) << 3);
            out.push((hdr & 0xFF) as u8);
            out.push(((hdr >> 8) & 0xFF) as u8);
            out.push(((hdr >> 16) & 0xFF) as u8);
            out.extend_from_slice(&payload[off..off + chunk_len]);
            off += chunk_len;
            if last == 1 {
                break;
            }
        }
        out
    }

    fn build_tar(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut buf);
            for (name, data) in entries {
                let mut hdr = tar::Header::new_gnu();
                hdr.set_size(data.len() as u64);
                hdr.set_mode(0o644);
                hdr.set_cksum();
                builder.append_data(&mut hdr, *name, *data).unwrap();
            }
            builder.finish().unwrap();
        }
        buf
    }

    #[test]
    fn extract_flat_and_wrapped_omp_succeeds() {
        let root = std::env::temp_dir().join(format!("otoha-omp-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();

        // 1. 扁平根布局
        let tar_bytes = build_tar(&[
            ("manifest.json", br#"{"ok":1}"#),
            ("COMPLETE", b"spec=omp/1.0\n"),
        ]);
        let omp_path = root.join("flat.omp");
        fs::write(&omp_path, wrap_zstd_raw_frame(&tar_bytes)).unwrap();
        assert!(is_omp_archive(&omp_path));
        let dst1 = root.join("out1");
        extract_omp_to_dir(&omp_path, &dst1).unwrap();
        assert_eq!(fs::read_to_string(dst1.join("COMPLETE")).unwrap(), "spec=omp/1.0\n");

        // 2. 单顶层外壳目录自动提平
        let wrapped_tar = build_tar(&[
            ("my-model/manifest.json", br#"{"ok":2}"#),
            ("my-model/COMPLETE", b"spec=omp/1.0\n"),
        ]);
        let omp2 = root.join("wrapped.omp");
        fs::write(&omp2, wrap_zstd_raw_frame(&wrapped_tar)).unwrap();
        let dst2 = root.join("out2");
        extract_omp_to_dir(&omp2, &dst2).unwrap();
        assert_eq!(fs::read_to_string(dst2.join("manifest.json")).unwrap(), r#"{"ok":2}"#);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn extract_rejects_symlink_entry() {
        let root = std::env::temp_dir().join(format!("otoha-omp-sym-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();

        let mut tar_buf = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_buf);
            let mut hdr = tar::Header::new_gnu();
            hdr.set_entry_type(EntryType::Symlink);
            hdr.set_size(0);
            hdr.set_mode(0o777);
            hdr.set_cksum();
            builder.append_link(&mut hdr, "evil", "/etc/passwd").unwrap();
            builder.finish().unwrap();
        }
        let omp_path = root.join("bad.omp");
        fs::write(&omp_path, wrap_zstd_raw_frame(&tar_buf)).unwrap();
        let err = extract_omp_to_dir(&omp_path, &root.join("out")).unwrap_err();
        assert!(err.to_string().contains("拒绝条目类型"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stage_rejects_self_or_ancestor_dir_and_persist_replaces_cleanly() {
        let root = std::env::temp_dir().join(format!("otoha-omp-stage-{}", uuid::Uuid::new_v4()));
        let models_root = root.join("models");
        let src = root.join("src-model");
        fs::create_dir_all(&models_root).unwrap();
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("COMPLETE"), "spec=omp/1.0\n").unwrap();

        // 拒绝将 models_root 或其父目录自身作为源目录导入（防止无限递归拷贝）。
        assert!(StagedModelDir::stage_for_import(&models_root, &models_root).is_err());
        assert!(StagedModelDir::stage_for_import(&root, &models_root).is_err());

        // 正常导入并替换已有目标目录，且不残留临时备份目录。
        let dst = models_root.join("demo");
        fs::create_dir_all(&dst).unwrap();
        fs::write(dst.join("old.txt"), "old").unwrap();

        let staged = StagedModelDir::stage_for_import(&src, &models_root).unwrap();
        staged.persist_to(&dst).unwrap();
        assert!(dst.join("COMPLETE").is_file());
        assert!(!dst.join("old.txt").exists());
        let leftovers: Vec<_> = fs::read_dir(&models_root)
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| n.starts_with(".omp-"))
            })
            .collect();
        assert!(leftovers.is_empty(), "不应残留临时目录: {leftovers:?}");

        let _ = fs::remove_dir_all(&root);
    }
}
