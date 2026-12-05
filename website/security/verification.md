---
title: 独立核验 SHA-256 与 GPG 签名
description: 使用 Get-FileHash、sha256sum 与 gpg --verify 独立核验 Otoha 安装包、.omp 模型归档与线上更新目录的 OpenPGP 分离签名。
---

# 独立核验 SHA-256 与 GPG 签名

`otohactl` 内置了纯 Rust OpenPGP / Ed25519 自动验签与 SHA-256 校验逻辑。如果你希望不依赖 Otoha 自身工具，也可以用系统自带哈希命令和本机 `gpg` 对安装包、`.omp` 模型和线上更新目录做独立复核。

## 1. 核验安装包与 `.omp` 模型 SHA-256

以当前公开发布版本 `v0.4.2-rc.1`（`Otoha-Setup-0.4.2-rc.1-x64.exe`）与首选旗舰模型 `otoha-20261205h.omp` 为例：

::: code-group
```powershell [Windows（PowerShell）]
# 核验 Windows 安装包
Get-FileHash .\Otoha-Setup-0.4.2-rc.1-x64.exe -Algorithm SHA256

# 核验手动下载的 .omp 模型包
Get-FileHash .\otoha-20261205h.omp -Algorithm SHA256
```

```bash [Linux / macOS]
sha256sum Otoha-Setup-0.4.2-rc.1-x64.exe
sha256sum otoha-20261205h.omp
```
:::

将输出的 64 位十六进制摘要与 [下载中心](/download)、[官方模型卡](/models/catalog) 或同源校验文件逐字核对：

- **Windows 安装包（`v0.4.2-rc.1`）**
  - 官方校验文件：[Otoha-Setup-0.4.2-rc.1-x64.sha256](https://otoha-updates.xyber-nova.space/releases/v0.4.2-rc.1/Otoha-Setup-0.4.2-rc.1-x64.sha256)
  - SHA-256：`cde9f9fde7521645d15a1516ef353fbe3ce4b135a81bf20033e3efd5462cfa93`
- **官方首选模型（`otoha-20261205h.omp`）**
  - SHA-256：`88787c3ff934dcd6dbaebfdbf577bb1b00b93c45226069dcb9e308a94938b9f0`

## 2. 使用本机 `gpg` 核验线上更新目录

线上更新目录（`https://otoha-api.xyber-nova.space/v1/catalog`）使用标准 OpenPGP 分离签名（ASCII Armored）。编译内置在官方发行版里的两把主密钥指纹如下：

| 密钥角色 | 40 位 OpenPGP 主密钥指纹 |
| :--- | :--- |
| 发版主签名密钥（日常目录签名） | `4C84 4E31 16EB 18AF 6625  9AB8 F9DA 9C74 D4FC 34D0` |
| 离线冷备应急密钥（主钥轮换 / 应急恢复） | `A447 33CF F7E1 E7F0 E8BD  18BD 8FD9 36DE B084 DF7B` |

导入官方公钥环 [otoha-archive-keyring.asc](https://otoha-updates.xyber-nova.space/repos/otoha-archive-keyring.asc) 后，执行以下命令即可独立验证线上目录未被任何中间节点篡改：

```bash
# 0. 导入官方签名主公钥（仅首次需要）
curl -fsSL https://otoha-updates.xyber-nova.space/repos/otoha-archive-keyring.asc | gpg --import

# 1. 下载线上签名信封
curl -fsSL https://otoha-api.xyber-nova.space/v1/catalog -o catalog-envelope.json

# 2. 拆出原始负载（payload）与分离签名（signature）
jq -rj '.payload' catalog-envelope.json > catalog-payload.json
jq -r  '.signature' catalog-envelope.json > catalog-payload.json.asc

# 3. 用本机 gpg 验证分离签名，核对主指纹属于上表两把官方指纹之一
gpg --status-fd 1 --verify catalog-payload.json.asc catalog-payload.json
```

验证通过时，`gpg` 会输出 `Good signature` 以及包含完整主指纹的 `VALIDSIG` 记录，证明目录中的下载链接、模型哈希与官方公告均由官方私钥签发。
