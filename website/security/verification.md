---
title: 独立核验 SHA-256 与 GPG 签名
description: 使用系统自带的 Get-FileHash、sha256sum 与 gpg --verify 独立核验 Otoha 安装包、.omp 模型和更新目录签名。
---

# 独立核验 SHA-256 与 GPG 签名

除了 `otohactl` 控制面内置的纯 Rust OpenPGP / Ed25519 自动验签和 SHA-256 校验，你也可以用系统自带工具或本机 `gpg` 对下载文件和线上更新目录做独立校验。

## 1. 核验 Windows 安装包与 `.omp` 模型 SHA-256

### Windows（PowerShell）

```powershell
# 核验 Windows 安装包
Get-FileHash .\Otoha-Setup-0.4.1-x64.exe -Algorithm SHA256

# 核验手动下载的 .omp 模型包
Get-FileHash .\otoha-20261202y.omp -Algorithm SHA256
```

把输出的 64 位十六进制哈希与 [下载中心](/download) 或 [官方模型卡](/models/catalog) 公布的摘要逐字比对，也可以直接对照同源校验文件：

- Windows 安装包校验文件：https://otoha-updates.xyber-nova.space/releases/v0.4.1/Otoha-Setup-0.4.1-x64.sha256

### Linux / macOS

```bash
sha256sum Otoha-Setup-0.4.1-x64.exe
sha256sum otoha-20261202y.omp
```

## 2. 使用本机 `gpg` 核验线上更新目录

线上更新目录（https://otoha-api.xyber-nova.space/v1/catalog）采用标准 OpenPGP 分离签名（ASCII Armored）。官方公布并编译内置在安装包里的两把主密钥指纹如下：

| 密钥角色 | 40 位 OpenPGP 主密钥指纹 |
| :--- | :--- |
| 发版主签名密钥（日常目录签名） | `4C84 4E31 16EB 18AF 6625  9AB8 F9DA 9C74 D4FC 34D0` |
| 离线冷备应急密钥（主钥轮换 / 应急恢复） | `A447 33CF F7E1 E7F0 E8BD  18BD 8FD9 36DE B084 DF7B` |

导入官方公钥（可直接从 [otoha-archive-keyring.asc](https://otoha-updates.xyber-nova.space/repos/otoha-archive-keyring.asc) 获取）后，用三条命令就能独立验证目录原文没有被中间节点篡改：

```bash
# 0. 导入官方签名主公钥（仅首次需要）
curl -fsSL https://otoha-updates.xyber-nova.space/repos/otoha-archive-keyring.asc | gpg --import

# 1. 下载线上签名信封
curl -fsSL https://otoha-api.xyber-nova.space/v1/catalog -o catalog-envelope.json

# 2. 拆出原始负载（payload）和分离签名（signature）
jq -rj '.payload' catalog-envelope.json > catalog-payload.json
jq -r  '.signature' catalog-envelope.json > catalog-payload.json.asc

# 3. 用本机 gpg 验证分离签名，确认主指纹属于上面的官方指纹之一
gpg --status-fd 1 --verify catalog-payload.json.asc catalog-payload.json
```

校验通过时，`gpg` 会输出 `Good signature` 以及包含完整主指纹的 `VALIDSIG` 行，说明目录里的下载地址、模型 SHA-256 和公告正文均为官方私钥签发。
