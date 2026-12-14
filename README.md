# NAT Desk

Rust / egui 桌面客户端，通过系统 OpenSSH 管理 Linux 服务器的 IPv4 iptables 规则。重点支持 `nat` 表中的 `SNAT` 和 `DNAT` 动作。也可查看和编辑 `filter`、`mangle`、`raw`、`security` 表中已有链的规则。

### 语言与外观 / Language & appearance

右上角选择 **中文 / English** 和 **浅色 / 深色**，无需重启。两项偏好保存在系统用户配置目录的 `NAT-Desk/appearance.conf`。切换时保留编辑内容、搜索条件及待确认命令。命令、规则备注和服务器输出保留原文。

Select **English** and **Light / Dark** in the top-right toolbar. Both preferences persist across restarts. Switching preserves drafts, filters and pending commands. Remote output, comments and commands stay in their original language.

## 使用

从 GitHub Releases 下载对应平台及架构的压缩包，解压后运行 Windows 的 `NAT-Desk.exe`、macOS 的 `NAT Desk.app` 或 Linux 的 `iptables-desktop`。macOS 包使用临时签名，未公证；Linux 需要桌面环境和 OpenGL。系统需有可通过 PATH 调用的 `ssh`。

1. 先在系统终端确认主机指纹，配置 SSH Agent 或 `~/.ssh/config` 中的密钥。目标服务器需支持非交互 SSH 命令、POSIX shell、免交互 `sudo -n`、`iptables`、`iptables-save` 及 `sha256sum`。客户端不收集密码。
2. 选择连接方式：直连填写目标主机、端口和用户；标准跳板额外填写 `user@bastion:22`，使用 OpenSSH `-J`；JumpServer 填写网关、端口（默认 2222）和管理员提供的完整资产直连登录名，如 `用户@账号@资产`。网关必须允许 SSH exec 并透传标准输出和退出码，交互菜单、动态口令提示和强制 PTY 模式不适用。
3. 点击「读取规则 / 刷新」，检查连接参数和将执行的命令，确认后才发起 SSH 请求。每次操作使用独立连接。
4. 按动作筛选，或搜索链名、地址、端口和备注。新增 SNAT 默认追加到 POSTROUTING，DNAT 默认追加到 PREROUTING。匹配端口范围用 `8000:8010`，转换地址可用 `192.0.2.10:8080`。复杂规则以参数方式编辑，保留扩展选项。自定义编辑只填写链名之后的参数，无需输入命令前缀。
5. 修改、删除使用原链中的真实序号。预览中的快照校验与修改作为同一批命令执行；若远端当前表与上次读取不符，会停止并提示刷新。校验与操作之间并非原子事务，应避免同时用其他工具修改。执行后重新读取核对。
6. 「保存到服务器」导出**所有 IPv4 表**。读取时根据 `/etc/os-release` 的 ID 选择格式，识别失败时需手动指定；确认页显示实际路径及命令。保存时复核系统类型，创建缺失目录，检查导出成功且包含 `COMMIT` 后才用同目录临时文件替换旧文件。

## 远端 Linux 兼容性 / Remote hosts

| 目标系统 | 保存方式（在 sudo shell 内） | 开机恢复所需服务 |
| --- | --- | --- |
| CentOS 7+ / RHEL 系 | `iptables-save` → `/etc/sysconfig/iptables` | `iptables-services` 提供的 `iptables.service` |
| Debian 11+ | `iptables-save` → `/etc/iptables/rules.v4` | `iptables-persistent` + `netfilter-persistent.service` |

所有远端请求统一由 `sudo -n /bin/sh -ec` 执行，包括系统识别、查询、快照校验、增删改、重定向和文件替换。需允许该非交互 sudo 调用且不强制 TTY。提权失败即停止。客户端本地 OpenSSH 使用当前桌面用户的密钥。规则操作使用 `iptables -t 表名 -S/-A/-R/-D`，不依赖新版的定时 `-w` 选项；遇到锁冲突请刷新重试。

适用前提是服务器已提供相互匹配的 `iptables` 和 `iptables-save`（legacy 或 nft 兼容前端），内核支持所选表和扩展。原生 nftables 或只安装 firewalld 的主机需先配置兼容工具。保存文件不会自动安装、启用或重启服务，也不会保存 IPv6。界面的系统名称表示保存格式，不是版本检测结果。

## GitHub 编译与发布

工作流 `.github/workflows/release.yml` 在 main 推送、PR、手动触发和 `v*` 标签时构建 Windows、macOS、Linux 的 AMD64 / ARM64 版本。CI 从固定提交下载并校验 Noto Sans SC 字体，编译时嵌入，发布包附带 SIL OFL 许可。Linux AMD64 作业运行 Rust 测试。各包可从 Actions 下载；六个作业都成功后，版本标签触发 GitHub Release，附 `SHA256SUMS.txt`。

发布新版本时先更新版本号并提交，再在仓库根目录执行（以下以 v0.3.0 为例）：

```powershell
git push origin main
git tag v0.3.0
git push origin v0.3.0
```
