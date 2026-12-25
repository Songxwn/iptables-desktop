# iptables-config-tool

Rust / egui 桌面客户端，通过系统 OpenSSH 管理 Linux 服务器的 IPv4 iptables 规则。重点支持 `nat` 表中的 `SNAT` 和 `DNAT` 动作。也可查看和编辑 `filter`、`mangle`、`raw`、`security` 表中已有链的规则。

### 语言与外观 / Language & appearance

右上角选择 **中文 / English** 和 **浅色 / 深色**，无需重启。两项偏好以及「动效」开关保存在系统用户配置目录的 `iptables-config-tool/appearance.conf`。切换时保留编辑内容、搜索条件及待确认命令。命令、规则备注和服务器输出保留原文。

The top-right toolbar switches **中文 / English**, **Light / Dark** and **Motion** without restarting. Preferences live in `iptables-config-tool/appearance.conf`. Switching preserves drafts, filters and pending commands. Remote output, comments and commands stay in their original language.

### 动态效果 / Motion

开启「动效」（默认开启）时界面包含以下动画，关闭后全部静止以节省资源：

- 顶部 Logo 的光泽扫过、工具栏底部的流光线条。
- 主区域背景中缓慢漂移的蓝、青、紫三色光晕（卡片略透明以便透出）。
- 空状态网络拓扑图：数据包沿链路流动、节点呼吸发光、中心环旋转、涟漪扩散。
- 主按钮悬停时浮现柔和光晕。
- 执行远程命令时的雷达波纹、跳动圆点与不定进度条。
- 切换视图（列表、编辑、确认、导出、执行中）时的淡入上滑过渡，以及状态栏呼吸圆点。

动画约 30 fps 重绘，窗口失去焦点时暂停。系统未提供「减少动态效果」自动检测，需要时请手动关闭「动效」。

## 使用

从 GitHub Releases 下载对应平台及架构的压缩包，解压后运行 Windows 的 `iptables-config-tool.exe` 或 Linux 的 `iptables-config-tool`。Linux 需要桌面环境和 OpenGL。系统需有可通过 PATH 调用的 `ssh`。

### Windows 安装包 / Windows installer

Windows 同时提供两种形式：`iptables-config-tool-windows-<架构>-setup.exe` 安装包和免安装 ZIP。安装包基于 Inno Setup 6，由 GitHub Actions 在 Windows 运行器上生成，未做代码签名，首次运行可能出现 SmartScreen 提示。

- 安装向导始终显示「选择安装位置」页面，可通过浏览按钮选择任意可写文件夹。默认位置是当前用户的程序目录（`%LOCALAPPDATA%\Programs\iptables-config-tool`），不需要管理员权限。
- 安装过程不申请提权。`C:\Program Files` 等受保护目录需要管理员权限，选择此类路径会写入失败，请改用用户可写目录。
- 可选创建桌面快捷方式；安装后在开始菜单和系统「应用和功能」中均可卸载。
- 安装内容仅为程序本体、README 和字体许可文件，不修改系统服务或防火墙。

The Windows setup `.exe` always shows a destination folder page and defaults to the per-user Programs folder, so no administrator rights are needed. Pick any writable folder. A portable ZIP is published alongside.

1. 先在系统终端确认主机指纹，选择 SSH 认证方式。目标服务器需支持非交互 SSH 命令、POSIX shell、免交互 `sudo -n`、`iptables`、`iptables-save` 及 `sha256sum`。
2. 选择连接方式：直连填写目标主机、端口和用户；标准跳板额外填写 `user@bastion:22`，使用 OpenSSH `-J`；JumpServer 填写网关、自定义端口（默认 2222）、JumpServer 用户名、目标资产地址或名称以及可选的资产账号。连接时先用 JumpServer 账号完成密码 / OTP 认证，再由软件在 KoKo 的 `Opt>` 文本菜单中自动搜索并选择资产、SSH 协议和账号，进入代理 shell 后执行已确认的命令。目标资产需为可通过 SSH 访问的 Linux 主机，账号应使用 JumpServer 已托管凭据；需要手动输入资产密码的账号会被拒绝。
3. 点击「读取规则 / 刷新」，执行前确认默认只列出将在远程服务器上以 sudo 执行的 `iptables` 命令；系统识别、快照校验和文件写入等辅助步骤可用「显示完整脚本」展开。确认后才发起 SSH 请求。每次操作使用独立连接。可复制该服务器命令自行核查。
4. 按动作筛选，或搜索链名、地址、端口和备注。新增 SNAT 默认追加到 POSTROUTING，DNAT 默认追加到 PREROUTING。匹配端口范围用 `8000:8010`，转换地址可用 `192.0.2.10:8080`。复杂规则以参数方式编辑，保留扩展选项。自定义编辑只填写链名之后的参数，无需输入命令前缀。
5. 修改使用原链中的真实序号（`-R`）。删除采用**完整规则精确匹配**（`iptables -D 链 完整规则参数`），不再按序号删除，避免列表过期或顺序变化时误删相邻规则。快照校验与修改作为同一批命令执行；若远端当前表与上次读取不符，会停止并提示刷新。校验与操作之间并非原子事务，应避免同时用其他工具修改。已有完全相同的重复规则时，iptables 会删除第一个匹配项。执行后重新读取核对。
6. 「保存到服务器」导出**所有 IPv4 表**。读取时根据 `/etc/os-release` 的 ID 选择格式，识别失败时需手动指定；确认页显示实际路径及命令。保存时复核系统类型，创建缺失目录，检查导出成功且包含 `COMMIT` 后才用同目录临时文件替换旧文件。

## SSH 执行日志 / SSH logs

点击底部状态栏「执行日志」，可在 SSH 执行期间查看目标和已用时间。记录从点击「确认执行」起计时，包含连接、认证和等待返回的时间。命令结束后可展开查看退出码、标准输出、错误输出及应用诊断。`exit 0` 只表示 SSH 进程成功退出，如果返回内容解析失败，操作仍标为失败。

默认显示 iptables 摘要，勾选「完整命令」可查看实际发送的 sudo 命令。可搜索主机、命令或输出，筛选失败、复制单条记录或导出匹配的 `.log`。日志仅在本次运行中保留最近 100 条，各文本字段最多保留 16 KiB，截断处有标记。清空只移除已完成记录。日志不采集 SSH 环境和认证参数；规则、主机地址和远端输出可能包含内部信息，分享前请核对。

Open **SSH logs** in the status bar to inspect operations, elapsed time, exit codes, stdout, stderr and diagnostics. Search, filter failures, copy an entry or export the matching records. The last 100 entries are held in memory only.

## 备份导出 / Backup export

左侧「打开备份导出」可勾选要导出的表（默认 `nat`、`filter`、`mangle`、`raw`，`security` 多数主机没有所以默认不勾），通过一次只读 SSH 请求读取后生成命令行文本，可复制或保存为 `.txt` 文件。文件名形如 `iptables-backup-<主机>-<时间>.txt`。

- 每一行都是一条带 `sudo` 的 `iptables` 命令：新建自定义链、追加规则、最后设置策略。**不含清空或删除命令**，恢复时不会先清空现有规则。
- 规则参数逐个重新加引号，备注中的 `$()`、引号等按字面量传给 `iptables`，不会被 shell 展开。
- 这是**只追加**的备份：恢复后原有规则仍在，重复的规则会叠加。完整替换请改用「保存到服务器」和系统的恢复服务。
- 生成的命令不会由本软件自动执行，需要管理员自行审阅后逐行运行。
- 任一表读取失败则整体失败并指出出错的表，不保留部分结果。服务器不支持的表请取消勾选。
- 导出后修改规则、切换服务器或重新读取规则会清空旧备份，避免误用过期内容。

Select **Open backup export** to read chosen tables and build one `sudo iptables` command per line, then copy or save them as a text file. Commands only create chains, append rules and set policies; nothing is flushed or deleted. The tool never runs the exported commands for you. Any failed table fails the whole export.

## 图标 / Icon

品牌图标由 `assets/make_icon.py` 生成（Pillow 绘制，可复现），源图为 `assets/icon-1024.png`。Windows 可执行文件的图标由 `build.rs` 通过 `winresource` 嵌入；窗口、任务栏和密码对话框在运行时加载同一 PNG（`ViewportBuilder::with_icon`，Wayland 使用 `iptables-config-tool` app id）。Linux 包附带 `iptables-config-tool.desktop` 及 `share/icons/hicolor` 下的 PNG，可按发行版方式安装。

Windows executables use the embedded icon; Linux ships a desktop entry with hicolor icons. Regenerate with `python assets/make_icon.py`.

## 我的会话 / Sessions

左侧输入会话名称，填写连接信息后点击「保存会话」。下次通过「打开已保存的会话」切换，支持新建、更新及删除。换一个名称保存可创建副本。切换时清空旧规则和密码，点击「读取规则」并核对目标后连接。

配置位于用户配置目录的 `iptables-config-tool/sessions.json`（Windows `%APPDATA%`、Linux `$XDG_CONFIG_HOME` 或 `~/.config`）。保存主机、端口、用户名、跳板、JumpServer 的目标资产地址/名称和账号、认证方式、私钥路径及规则表。密码、私钥内容、密钥口令和 API 令牌不写入会话文件。升级前的 `NAT-Desk` 目录配置会在首次保存前继续被读取。v0.13 及更早的 JumpServer 会话会自动迁移用户名和账号；旧的 `用户@账号@资产UUID` 目标无法在 `Opt>` 菜单中搜索，需要重新用资产浏览选择一次地址。

Name the connection and select **Save session**. Use **Open saved session** to reuse it. Passwords, key contents, passphrases and API tokens are excluded from saved profiles.

## SSH 认证 / SSH authentication

SSH 直连、JumpServer SSH 终端及 ProxyJump 最终目标均支持以下选项：

- **自动 / Auto**：使用现有 OpenSSH 配置、默认密钥或 SSH Agent，保持非交互模式。
- **密码 / 动态口令 · 交互输入 / Password / OTP · prompt**：JumpServer 模式下显示为「密码 + 动态口令 · 交互输入」，从「自动」切换到 JumpServer 时会自动选中。侧栏登录密码可选：填写后仅交给首个明确的密码提示；留空则密码也会弹窗询问。OpenSSH 优先使用 keyboard-interactive，按服务器要求逐个弹窗询问密码、OTP / MFA / 验证码等，每次提示使用独立的置顶输入窗口。JumpServer 返回多个 MFA 方式选项或登录确认 `[Y/n]` 时也会弹窗，输入序号或 `y/n`。OTP 始终在弹窗中输入，不写入侧栏、命令、环境变量或会话文件；侧栏密码也不会提交给 OTP、「密码 + OTP」组合提示或验证方式选择提示。切换会话或更改连接信息后需重新输入。
- **私钥文件 / Private key file**：使用文件选择器选择本机 OpenSSH 支持的私钥（非 `.pub`），也可输入绝对路径。加密私钥按提示输入口令。JumpServer 模式使用堡垒机账号绑定的密钥，并允许在公钥认证后继续通过 keyboard-interactive 完成 OTP 或登录确认。

弹窗使用 OpenSSH 的 `SSH_ASKPASS_REQUIRE=force`（建议本机 OpenSSH 8.4+），通过进程管道返回一次性输入，不将密码、OTP 或口令写入命令、环境变量或配置文件。主机指纹确认不会交给密码弹窗：`StrictHostKeyChecking=yes` 只接受 `known_hosts` 中已有的记录。SSH 登录密码不用于 sudo，也不代替资产查询 API 令牌。ProxyJump 的中间跳板不会收到目标主机的侧栏密码，可单独在 `~/.ssh/config` 配置。首次使用请在系统终端验证目标和跳板指纹。

Choose **Password / OTP · prompt** for JumpServer password + OTP logins. The sidebar password is optional; when blank, each password / OTP / MFA prompt opens its own always-on-top window. JumpServer MFA option lists and login confirmations `[Y/n]` also open a prompt for the option number or `y/n`. Only a plain password prompt can use the one-use sidebar secret. OTP, combined and choice prompts are always entered interactively and never saved. Each operation opens a new connection. The SSH login is separate from JumpServer API access and remote `sudo -n`. JumpServer key logins may continue with keyboard-interactive for an OTP or login confirmation.

## JumpServer SSH 终端 / JumpServer SSH terminal

连接流程参考官方说明 <https://www.jumpserver.com/blog/connecting-via-ssh-terminal>：连接的是 JumpServer 网关本身，先以 JumpServer 用户登录，再在 KoKo 的交互菜单中选择资产和账号。软件会自动完成菜单交互；旧的 `用户@账号@资产UUID` 直连登录名不再作为连接方式。

1. 选择 **JumpServer SSH 终端**，填写 JumpServer 主机、自定义 SSH 端口（默认 2222，可改为实际端口）、JumpServer 用户名、目标资产地址或名称，以及可选的资产账号。认证方式会自动切为「密码 + 动态口令 · 交互输入」。
2. 可在侧栏直接输入目标资产和账号；也可以点击「浏览 / 搜索我的资产」，从 JumpServer API 选择授权资产。API 方式需要确认 Web 站点 HTTPS 地址（如 `https://jms.example.com`，可含代理前缀，无需 `/api/v1`；Web 入口可与 SSH 网关不同），填写私有 `Token` 或临时 `Bearer` 令牌值；多组织环境可填组织 UUID。令牌仅在内存使用。查询通过 HTTPS GET `/api/v1/perms/users/self/assets/` 完成，需要“我的资产”权限，证书需被本机信任。
3. 点击资产行的「选择」后，软件自动填入 JumpServer 用户名、资产地址、资产名称和资产账号；其中资产名称用于在同一地址对应多台资产时消歧。API 令牌不用于 SSH 登录，OTP 也不会保存。
4. 点击「读取规则」并确认后，软件使用 `ssh -tt -l <JumpServer 用户名>` 打开远程 PTY（不附带远程命令，与文章的标准终端流程一致）。认证按提示弹窗完成密码、OTP / 验证码、MFA 方式选择和登录确认。
5. 登录后等待 `Opt>` 菜单，自动发送 `/目标资产` 搜索；遇到 `Asset>` 列表时选择与地址/名称匹配的编号（必要时翻页 `n`），遇到 `Protocol>` 时选择 `ssh`，遇到 `Account>` 时选择指定账号（未指定则选第一项）。只有一个结果和唯一协议/账号时 KoKo 会直接进入对应提示。
6. 进入目标资产 shell 后，软件通过随机起止标记执行已确认的 `sudo -n /bin/sh -ec '…'` 命令，只提取标记之间的输出和退出码；菜单、MOTD、命令回显和 shell 提示符不会混入规则结果。命令结束或失败后连接会关闭。
7. 仅支持 JumpServer 已托管凭据的资产账号。若目标账号要求手动密码、未找到资产或账号、资产没有 SSH 协议、JumpServer 返回菜单/错误或超时，操作会失败并显示相关终端输出。每条规则操作都会重新登录、选择资产并执行，不复用会话。
8. 已适配 KoKo v4.10 的经典提示（`Opt>`、`[Host]>`、共用 `ID>` 的协议/账号表）以及新版文本菜单（`Opt>`、`Asset>`、`Protocol>`、`Account>`）。如果新版 KoKo 默认进入全屏 TUI，软件检测到备用屏幕序列后会自动发送 `t` 切换到经典文本菜单；KoKo 会把该选择保存为当前 JumpServer 用户的终端偏好。若该版本只有全屏 TUI 而没有 `Opt>` 文本菜单，切换失败后会报错并提示改用支持文本菜单的版本。

Select **JumpServer SSH terminal**, enter the gateway, any custom port (default 2222), JumpServer username, target asset address or name and optional asset account. The app logs in as the JumpServer user (password / OTP prompts), waits for the `Opt>` text menu, searches `/asset`, chooses the matching asset, `ssh` protocol and account, and finally runs the confirmed command in the proxied shell. Both the KoKo v4.10 classic prompts (`Opt>`, `[Host]>`, shared `ID>` tables, including zh/en labels) and the newer text prompts (`Asset>`, `Protocol>`, `Account>`) are supported. Output is read between per-command markers together with the remote exit code. Only accounts with stored credentials are supported; a manual asset password prompt aborts the operation. If KoKo enters its full-screen TUI, the app sends `t` to switch to the classic text menu, which KoKo saves as that user's terminal preference; TUI-only versions without an `Opt>` text menu fail with an explanatory error. The API asset browser only fills the username, asset and account fields; its token is never used for SSH.

## 远端 Linux 兼容性 / Remote hosts

| 目标系统 | 保存方式（在 sudo shell 内） | 开机恢复所需服务 |
| --- | --- | --- |
| CentOS 7+ / RHEL 系 | `iptables-save` → `/etc/sysconfig/iptables` | `iptables-services` 提供的 `iptables.service` |
| Debian 11+ | `iptables-save` → `/etc/iptables/rules.v4` | `iptables-persistent` + `netfilter-persistent.service` |

所有远端请求统一由 `sudo -n /bin/sh -ec` 执行，包括系统识别、查询、快照校验、增删改、重定向和文件替换。直连与 ProxyJump 不分配 TTY；JumpServer SSH 终端为进入交互菜单会分配远程 PTY，但 sudo 仍使用 `-n` 非交互模式。需允许该 sudo 调用且不弹出密码提示。提权失败即停止。规则操作使用 `iptables -t 表名 -S/-A/-R/-D`，不依赖新版的定时 `-w` 选项；遇到锁冲突请刷新重试。

适用前提是服务器已提供相互匹配的 `iptables` 和 `iptables-save`（legacy 或 nft 兼容前端），内核支持所选表和扩展。原生 nftables 或只安装 firewalld 的主机需先配置兼容工具。保存文件不会自动安装、启用或重启服务，也不会保存 IPv6。界面的系统名称表示保存格式，不是版本检测结果。

## GitHub 编译与发布

工作流 `.github/workflows/release.yml` 在 main 推送、PR、手动触发和 `v*` 标签时构建 Windows 与 Linux 的 AMD64 / ARM64 版本。CI 从固定提交下载并校验 Noto Sans SC 字体，编译时嵌入，发布包附带 SIL OFL 许可。Linux AMD64 作业运行 Rust 测试。各包可从 Actions 下载；四个作业都成功后，版本标签触发 GitHub Release，附 `SHA256SUMS.txt`。

发布新版本时先更新版本号并提交，再在仓库根目录执行（以下以 v0.14.0 为例）：

```powershell
git push origin main
git tag v0.14.0
git push origin v0.14.0
```
